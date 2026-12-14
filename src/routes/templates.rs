//! Templates: the gallery, using one, saving an object as one, the page of a template,
//! and "Duplicate". The rights are decided by `template_use`, `template_save` and
//! `object_copy`.

use super::{Hx, frame};
use crate::auth::CurrentUser;
use crate::db::{AppError, AppResult, Db};
use crate::model::{nodes, templates};
use crate::server::AppState;
use crate::views::node_url;
use crate::views::templates as v;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use maud::Markup;
use serde::Deserialize;
use serde_json::json;
use uuid::Uuid;

/// The answer to something that made an object: the browser goes there.
fn go(status: StatusCode, id: Uuid, url: String) -> AppResult<Response> {
    let mut h = HeaderMap::new();
    h.insert(
        "hx-redirect",
        HeaderValue::from_str(&url).map_err(|e| AppError::Internal(e.into()))?,
    );
    Ok((status, h, Json(json!({ "id": id, "url": url }))).into_response())
}

#[derive(Deserialize)]
pub struct GalleryQuery {
    container: Uuid,
}

/// `GET /ui/templates?container=`: the gallery, to use a template in that container.
pub async fn gallery(db: Db, Query(q): Query<GalleryQuery>) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    let place = nodes::get(&mut c, q.container)
        .await?
        .filter(|n| n.deleted_at.is_none())
        .ok_or(AppError::NotFound)?;
    if !place.can_write() {
        return Err(AppError::Forbidden);
    }
    let list = templates::list(&mut c).await?;
    let ids: Vec<Uuid> = list.iter().map(|t| t.id).collect();
    let outlines = templates::outlines(&mut c, &ids).await?;
    Ok(v::gallery_dialog(&list, &outlines, place.id, &place.title))
}

/// `GET /templates`
pub async fn page(db: Db, user: CurrentUser, hx: Hx) -> AppResult<Response> {
    let (list, outlines) = {
        let mut c = db.conn().await?;
        let list = templates::list(&mut c).await?;
        let ids: Vec<Uuid> = list.iter().map(|t| t.id).collect();
        let outlines = templates::outlines(&mut c, &ids).await?;
        (list, outlines)
    };
    let f = frame(&db, &user, hx, None, &[]).await?;
    Ok(v::gallery_page(f, &list, &outlines).into_response())
}

/// `GET /templates/{id}`
pub async fn template(
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Path(id): Path<Uuid>,
) -> AppResult<Response> {
    let (t, outlines) = {
        let mut c = db.conn().await?;
        let t = templates::get(&mut c, id)
            .await?
            .ok_or(AppError::NotFound)?;
        let outlines = templates::outlines(&mut c, &[id]).await?;
        (t, outlines)
    };
    let f = frame(&db, &user, hx, None, &[]).await?;
    Ok(v::template_page(f, &t, &outlines).into_response())
}

#[derive(Deserialize)]
pub struct UseForm {
    container: Uuid,
}

/// `POST /ui/templates/{id}/use`: a copy of the blueprint in the container.
pub async fn use_template(
    State(st): State<AppState>,
    db: Db,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Form(f): Form<UseForm>,
) -> AppResult<Response> {
    // A copy can create tables: a schema change, in a transaction of its own.
    db.fresh(&st.pool, user.id).await?;
    let mut c = db.conn().await?;
    if templates::get(&mut c, id).await?.is_none() {
        return Err(AppError::NotFound);
    }
    nodes::must_read(&mut c, f.container).await?;
    let (made, facet) = templates::use_in(&mut c, id, f.container).await?;
    go(StatusCode::CREATED, made, node_url(&facet, made))
}

/// `GET /ui/templates/save/{id}`: the dialog that asks for name and description.
pub async fn save_dialog(db: Db, Path(id): Path<Uuid>) -> AppResult<Markup> {
    let node = nodes::get(&mut *db.conn().await?, id)
        .await?
        .filter(|n| n.deleted_at.is_none())
        .ok_or(AppError::NotFound)?;
    if !matches!(node.facet.as_str(), "document" | "datatable" | "space") {
        return Err(AppError::Rule(
            "Documents, tables and spaces can be saved as templates".into(),
        ));
    }
    if !node.can_write() {
        return Err(AppError::Forbidden);
    }
    let restricted = crate::model::sharing::restricted_inside(&mut *db.conn().await?, id).await?;
    Ok(v::save_dialog(id, &node.facet, &node.title, restricted))
}

#[derive(Deserialize)]
pub struct SaveForm {
    name: String,
    #[serde(default)]
    description: String,
}

/// `POST /ui/templates/save/{id}`: saves the object as a template and shows it.
pub async fn save(
    State(st): State<AppState>,
    db: Db,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Form(f): Form<SaveForm>,
) -> AppResult<Response> {
    db.fresh(&st.pool, user.id).await?;
    let mut c = db.conn().await?;
    nodes::visible_facet(&mut c, id).await?;
    let made = templates::save(&mut c, id, &f.name, &f.description).await?;
    go(StatusCode::CREATED, made, format!("/templates/{made}"))
}

/// `POST /ui/templates/{id}`: name and description.
pub async fn update(db: Db, Path(id): Path<Uuid>, Form(f): Form<SaveForm>) -> AppResult<Response> {
    templates::update(&mut *db.conn().await?, id, &f.name, &f.description).await?;
    go(StatusCode::OK, id, format!("/templates/{id}"))
}

#[derive(Deserialize)]
pub struct Confirmed {
    #[serde(default)]
    confirm: bool,
}

/// `POST /ui/nodes/{id}/duplicate`: a copy beside the original. When the original or
/// something in it has an access list of its own, the copy would not have it: the answer
/// is then a dialog that says so (200, for `#dialog-root`), and the copy is made by the
/// same request with `?confirm=true`.
pub async fn duplicate(
    State(st): State<AppState>,
    db: Db,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Query(q): Query<Confirmed>,
) -> AppResult<Response> {
    db.fresh(&st.pool, user.id).await?;
    let mut c = db.conn().await?;
    let (facet, _) = nodes::visible_facet(&mut c, id).await?;
    if !matches!(facet.as_str(), "document" | "datatable" | "space") {
        return Err(AppError::Rule(
            "Documents, tables and spaces can be duplicated".into(),
        ));
    }
    // The question is for a copy that can be made: who may not make it, or asks for the
    // copy of a root space, gets the function's own answer below.
    let node = nodes::get(&mut c, id).await?.ok_or(AppError::NotFound)?;
    let possible = node.can_write() && node.container_id.is_some();
    if possible && !q.confirm && crate::model::sharing::restricted_inside(&mut c, id).await? {
        let mut h = HeaderMap::new();
        h.insert("hx-retarget", HeaderValue::from_static("#dialog-root"));
        h.insert("hx-reswap", HeaderValue::from_static("innerHTML"));
        return Ok((h, v::duplicate_dialog(id, &node.title)).into_response());
    }
    let (made, facet) = templates::duplicate(&mut c, id).await?;
    go(StatusCode::CREATED, made, node_url(&facet, made))
}
