//! htmx fragments and node actions under `/ui/`.

use crate::auth::CurrentUser;
use crate::db::{AppError, AppResult, Db};
use crate::model::nodes;
use crate::server::AppState;
use crate::views::{layout::display_title, node as v, node_url, parts};
use axum::Form;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use maud::Markup;
use serde::Deserialize;
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Deserialize, Default)]
pub struct TreeQuery {
    current: Option<Uuid>,
    #[serde(default)]
    depth: usize,
}

/// The whole sidebar tree, with the ancestors of `current` expanded.
pub async fn tree_root(db: Db, user: CurrentUser, Query(q): Query<TreeQuery>) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    let roots = nodes::roots(&mut c).await?;
    let orphans = nodes::orphans(&mut c).await?;
    let mut expanded = HashMap::new();
    if let Some(cur) = q.current {
        let path = nodes::path(&mut c, cur).await?;
        for crumb in path.iter().take(path.len().saturating_sub(1)) {
            expanded.insert(crumb.id, nodes::children(&mut c, crumb.id).await?);
        }
    }
    Ok(parts::tree(
        &roots,
        &orphans,
        &expanded,
        q.current,
        user.is_master,
    ))
}

/// The children of one node, for lazy loading.
pub async fn tree_children(
    db: Db,
    Path(id): Path<Uuid>,
    Query(q): Query<TreeQuery>,
) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    let (_, deleted) = nodes::visible_facet(&mut c, id).await?;
    if deleted {
        return Err(AppError::NotFound);
    }
    let children = nodes::children(&mut c, id).await?;
    Ok(parts::tree_children(&children, q.depth))
}

#[derive(Deserialize)]
pub struct CreateForm {
    /// A container id, or "root" for a new top-level space.
    container: String,
    facet: String,
}

/// Creates an "Untitled" object and sends the browser to it.
pub async fn create_node(
    State(st): State<AppState>,
    db: Db,
    user: CurrentUser,
    Form(f): Form<CreateForm>,
) -> AppResult<Response> {
    if f.facet == "datatable" {
        // Creating a table creates its row table and view: a schema change, in its own
        // short transaction (see `Db::fresh`).
        db.fresh(&st.pool, user.id).await?;
    }
    let id = if f.container == "root" && f.facet == "space" {
        nodes::create_root_space(&mut *db.conn().await?).await?
    } else {
        let container: Uuid = f
            .container
            .parse()
            .map_err(|_| AppError::BadRequest("invalid container".into()))?;
        nodes::create(&mut *db.conn().await?, container, &f.facet).await?
    };
    let url = format!("{}?new=1", node_url(&f.facet, id));
    let mut h = HeaderMap::new();
    h.insert(
        "hx-redirect",
        HeaderValue::from_str(&url).map_err(|e| AppError::Internal(e.into()))?,
    );
    Ok((
        StatusCode::OK,
        h,
        Json(serde_json::json!({ "id": id, "url": url })),
    )
        .into_response())
}

#[derive(Deserialize)]
pub struct RenameForm {
    title: String,
}

pub async fn rename(
    db: Db,
    Path(id): Path<Uuid>,
    Form(f): Form<RenameForm>,
) -> AppResult<Response> {
    nodes::rename(&mut *db.conn().await?, id, &f.title).await?;
    Ok(
        Json(serde_json::json!({ "id": id, "title": display_title(f.title.trim()) }))
            .into_response(),
    )
}

#[derive(Deserialize)]
pub struct MoveForm {
    container: Uuid,
}

pub async fn move_node(
    db: Db,
    Path(id): Path<Uuid>,
    Form(f): Form<MoveForm>,
) -> AppResult<Response> {
    let mut c = db.conn().await?;
    let (facet, _) = nodes::visible_facet(&mut c, id).await?;
    let old: Option<Uuid> = sqlx::query_scalar("select container_id from object where id = $1")
        .bind(id)
        .fetch_one(&mut *c)
        .await?;
    nodes::move_to(&mut c, id, f.container).await?;
    // The database announces the move with the new container. Whoever is looking at the
    // old one must hear of it too; like every notification this one is sent at commit.
    if let Some(old) = old.filter(|o| *o != f.container) {
        sqlx::query("select pg_notify('op', $1)")
            .bind(format!("{id} {old}"))
            .execute(&mut *c)
            .await?;
    }
    let target = nodes::get(&mut c, f.container)
        .await?
        .map(|n| n.title)
        .unwrap_or_default();
    let event = serde_json::json!({
        "moved": { "id": id, "from": old, "to": f.container, "url": node_url(&facet, id) },
        "toast": { "message": format!("Moved to {}", display_title(&target)) },
        "close-dialog": true,
    });
    let mut h = HeaderMap::new();
    h.insert(
        "hx-trigger",
        HeaderValue::from_str(&event.to_string()).map_err(|e| AppError::Internal(e.into()))?,
    );
    Ok((StatusCode::NO_CONTENT, h).into_response())
}

pub async fn delete(db: Db, Path(id): Path<Uuid>) -> AppResult<Response> {
    let mut c = db.conn().await?;
    let container: Option<Uuid> =
        sqlx::query_scalar("select container_id from object where id = $1")
            .bind(id)
            .fetch_optional(&mut *c)
            .await?
            .flatten();
    let facet = nodes::visible_facet(&mut c, id)
        .await
        .map(|(f, _)| f)
        .unwrap_or_default();
    nodes::delete(&mut c, id).await?;
    let container_url = match container {
        Some(cid) => nodes::get(&mut c, cid)
            .await?
            .map(|n| match n.facet.as_str() {
                "datatable" => format!("/t/{cid}"),
                // A template lies in the templates space, which is no place to go to.
                "space" if facet == "template" => "/templates".into(),
                f => node_url(f, cid),
            }),
        None => None,
    };
    Ok(Json(
        serde_json::json!({ "id": id, "container": container, "container_url": container_url }),
    )
    .into_response())
}

pub async fn restore(db: Db, Path(id): Path<Uuid>) -> AppResult<Response> {
    nodes::restore(&mut *db.conn().await?, id).await?;
    Ok(Json(serde_json::json!({ "id": id })).into_response())
}

#[derive(Deserialize)]
pub struct ReorderForm {
    position: f64,
}

/// `POST /ui/nodes/{id}/reorder`: a new place among the siblings (a tree entry, or a card
/// within its column of a board).
pub async fn reorder(
    db: Db,
    Path(id): Path<Uuid>,
    Form(f): Form<ReorderForm>,
) -> AppResult<StatusCode> {
    nodes::reorder(&mut *db.conn().await?, id, f.position).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct StateForm {
    state: String,
}

pub async fn set_state(
    db: Db,
    Path(id): Path<Uuid>,
    Form(f): Form<StateForm>,
) -> AppResult<Response> {
    let mut c = db.conn().await?;
    nodes::set_state(&mut c, id, &f.state).await?;
    // Any object with a workflow: pages, tickets and rows of tables.
    Ok(super::tickets::state_markup(&mut c, id)
        .await?
        .ok_or(AppError::NotFound)?
        .into_response())
}

pub async fn move_dialog(db: Db, Path(id): Path<Uuid>) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    let node = nodes::get(&mut c, id).await?.ok_or(AppError::NotFound)?;
    if node.deleted_at.is_some() {
        return Err(AppError::NotFound);
    }
    if !node.can_write() {
        return Err(AppError::Forbidden);
    }
    let places = nodes::places(&mut c).await?;
    Ok(v::move_dialog(id, &node.title, node.container_id, &places))
}
