//! Full pages: home, space, document, trash.

use super::{Hx, frame};
use crate::auth::CurrentUser;
use crate::db::{AppError, AppResult, Db};
use crate::model::{documents, nodes, tables, tags, tickets, views};
use crate::views::node as v;
use crate::views::table as tv;
use crate::views::tickets as kv;
use crate::views::viewbar as vb;
use axum::extract::{Path, Query};
use axum::response::{IntoResponse, Redirect, Response};
use serde::Deserialize;
use uuid::Uuid;

pub async fn home(db: Db) -> AppResult<Response> {
    let home = nodes::home_id(&mut *db.conn().await?).await?;
    match home {
        Some(id) => Ok(Redirect::to(&format!("/s/{id}")).into_response()),
        None => Err(AppError::NotFound),
    }
}

#[derive(Deserialize, Default)]
pub struct SpaceQuery {
    /// "tickets" for the Tickets tab, "tags" for the Tags tab; anything else shows the pages.
    #[serde(default)]
    tab: Option<String>,
    /// The view of the Tickets tab: "board" (default) or "grid".
    #[serde(default)]
    view: Option<String>,
}

pub async fn space(
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Path(id): Path<Uuid>,
    Query(q): Query<SpaceQuery>,
) -> AppResult<Response> {
    let (node, crumbs, children, transitions, tabs, tickets) = {
        let mut c = db.conn().await?;
        let node = nodes::get_live(&mut c, id, "space")
            .await?
            .ok_or(AppError::NotFound)?;
        // The templates space is no place of its own: its page is the gallery.
        if node.container_id.is_none() {
            let templates: bool = sqlx::query_scalar(
                "select exists (select 1 from core_ref where name = 'templates' and object_id = $1)",
            )
            .bind(id)
            .fetch_one(&mut *c)
            .await?;
            if templates {
                return Ok(axum::response::Redirect::to("/templates").into_response());
            }
        }
        let crumbs = nodes::path(&mut c, id).await?;
        let children = nodes::space_children(&mut c, id).await?;
        let transitions = nodes::transitions(&mut c, id).await?;
        let active = q.tab.as_deref().unwrap_or_default();
        let on_tickets = active == "tickets";
        let count = tickets::count(&mut c, id).await?;
        let space_tags = tags::in_space(&mut c, id).await?;
        let tabs = kv::space_tabs(id, active, children.len(), count, space_tags.len());
        let tab = if active == "tags" {
            Some(crate::views::tags::tags_tab(
                id,
                &space_tags,
                node.can_write(),
            ))
        } else if on_tickets {
            let saved = views::of_source(&mut c, id).await?;
            let (view, builtin) = pick(&saved, q.view.as_deref(), "board")?;
            Some(kv::tickets_tab(&vb::Shown {
                source: id,
                tickets: true,
                rights: node.rights,
                saved: &saved,
                view,
                builtin,
                incomplete: false,
            }))
        } else {
            None
        };
        (node, crumbs, children, transitions, tabs, tab)
    };
    let f = frame(&db, &user, hx, Some(id), &v::path_ids(&crumbs)).await?;
    Ok(v::space_page(f, &node, &crumbs, &children, &transitions, tabs, tickets).into_response())
}

pub async fn document(
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Path(id): Path<Uuid>,
) -> AppResult<Response> {
    let (node, crumbs, transitions, column, text, below) = {
        let mut c = db.conn().await?;
        let node = nodes::get_live(&mut c, id, "document")
            .await?
            .ok_or(AppError::NotFound)?;
        let crumbs = nodes::path(&mut c, id).await?;
        let transitions = nodes::transitions(&mut c, id).await?;
        let column = documents::body_column(&mut c).await?;
        let text = documents::body_text(&mut c, id).await?;
        let files = super::files::attachments_section(&mut c, id, node.can_write()).await?;
        let linked = super::refs::linked_section(&mut c, id).await?;
        let comments = super::messages::comments_section(&mut c, &user, id).await?;
        let below = maud::html! { (files) (linked) (comments) };
        (node, crumbs, transitions, column, text, below)
    };
    let f = frame(&db, &user, hx, Some(id), &v::path_ids(&crumbs)).await?;
    Ok(v::document_page(f, &node, &crumbs, &transitions, column, &text, below).into_response())
}

pub async fn trash(db: Db, user: CurrentUser, hx: Hx) -> AppResult<Response> {
    let items = {
        let mut c = db.conn().await?;
        let mut items = nodes::trash(&mut c).await?;
        for it in items
            .iter_mut()
            .filter(|i| i.facet == "row" && i.title.is_none())
        {
            it.title = tables::title_of_row(&mut c, it.id).await?;
        }
        items
    };
    let f = frame(&db, &user, hx, None, &[]).await?;
    Ok(v::trash_page(f, &items).into_response())
}

#[derive(Deserialize, Default)]
pub struct TableQuery {
    /// A saved view of the table; without it, the grid of all rows.
    #[serde(default)]
    view: Option<String>,
}

/// The saved view an address names, or the built-in one. An address that names a view
/// that is not there is not found.
fn pick<'a>(
    saved: &'a [views::View],
    key: Option<&str>,
    default: &'static str,
) -> AppResult<(Option<&'a views::View>, &'static str)> {
    match key {
        None | Some("") => Ok((None, default)),
        Some("grid") => Ok((None, "grid")),
        Some("board") => Ok((None, default)),
        Some(k) => {
            let id: Uuid = k.parse().map_err(|_| AppError::NotFound)?;
            let v = saved
                .iter()
                .find(|v| v.id == id)
                .ok_or(AppError::NotFound)?;
            Ok((Some(v), default))
        }
    }
}

pub async fn table(
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Path(id): Path<Uuid>,
    Query(q): Query<TableQuery>,
) -> AppResult<Response> {
    let (node, crumbs, table, incomplete, saved, linked) = {
        let mut c = db.conn().await?;
        let node = nodes::get_live(&mut c, id, "datatable")
            .await?
            .ok_or(AppError::NotFound)?;
        let table = tables::load(&mut c, id).await?.ok_or(AppError::NotFound)?;
        let crumbs = nodes::path(&mut c, id).await?;
        let incomplete = tables::incomplete(&mut c, id).await?;
        let saved = views::of_source(&mut c, id).await?;
        let linked = super::refs::linked_section(&mut c, id).await?;
        (node, crumbs, table, incomplete, saved, linked)
    };
    let (view, builtin) = pick(&saved, q.view.as_deref(), "grid")?;
    let shown = vb::Shown {
        source: id,
        tickets: false,
        rights: table.rights,
        saved: &saved,
        view,
        builtin,
        incomplete,
    };
    let f = frame(&db, &user, hx, Some(id), &v::path_ids(&crumbs)).await?;
    Ok(tv::table_page(f, &node, &table, &crumbs, &shown, linked).into_response())
}

#[derive(Deserialize, Default)]
pub struct RowQuery {
    /// Render for the side panel instead of as a page.
    #[serde(default)]
    panel: Option<String>,
}

pub async fn row(
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Path((id, row)): Path<(Uuid, Uuid)>,
    Query(q): Query<RowQuery>,
) -> AppResult<Response> {
    let (table, data, rights, crumbs, below, state) = {
        let mut c = db.conn().await?;
        let table = tables::load(&mut c, id).await?.ok_or(AppError::NotFound)?;
        let data = tables::row(&mut c, &table, row)
            .await?
            .ok_or(AppError::NotFound)?;
        let rights = nodes::my_rights(&mut c, row).await?;
        // The table's path is shown only when the table itself is readable, which it is here.
        let crumbs = nodes::path(&mut c, id).await?;
        let files = super::files::attachments_section(&mut c, row, rights & 4 != 0).await?;
        let linked = super::refs::linked_section(&mut c, row).await?;
        let comments = super::messages::comments_section(&mut c, &user, row).await?;
        let below = maud::html! { (files) (linked) (comments) };
        // Rows of a table with a workflow show their state above the fields.
        let state = super::tickets::state_markup(&mut c, row).await?;
        (table, data, rights, crumbs, below, state)
    };
    if q.panel.is_some() {
        return Ok(tv::row_panel(&table, &data, rights, state, below).into_response());
    }
    let f = frame(&db, &user, hx, Some(id), &v::path_ids(&crumbs)).await?;
    Ok(tv::row_page(f, &table, &data, rights, &crumbs, state, below).into_response())
}
