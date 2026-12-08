//! Tickets: the page and panel of one ticket, creating one, the board of a space, and
//! "My tickets". Cells are read and written through the row API with the space as source.

use super::{Hx, frame};
use crate::auth::CurrentUser;
use crate::db::{AppError, AppResult, Db};
use crate::model::{nodes, tables, tickets};
use crate::views::node::path_ids;
use crate::views::tickets as v;
use axum::extract::{Path, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use maud::Markup;
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;

#[derive(Deserialize, Default)]
pub struct PageQuery {
    /// Render for the side panel instead of as a page.
    #[serde(default)]
    panel: Option<String>,
}

/// `GET /k/{id}`: the ticket as a page, or with `?panel=1` for the side panel.
pub async fn page(
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Path(id): Path<Uuid>,
    Query(q): Query<PageQuery>,
) -> AppResult<Response> {
    let mut c = db.conn().await?;
    let head = tickets::head(&mut c, id).await?.ok_or(AppError::NotFound)?;
    // The fields come from the catalog. The space itself may be hidden from someone the
    // ticket was shared with: the fields are those of the ticket facet either way.
    let table = match tables::tickets_of(&mut c, head.space).await? {
        Some(t) => t,
        None => tables::tickets_unscoped(&mut c, head.space).await?,
    };
    let row = tables::row(&mut c, &table, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let transitions = nodes::transitions(&mut c, id).await?;
    let files = super::files::attachments_section(&mut c, id, head.rights & 4 != 0).await?;
    let comments = super::messages::comments_section(&mut c, &user, id).await?;
    let below = maud::html! { (files) (comments) };
    if q.panel.is_some() {
        return Ok(v::ticket_panel(&table, &row, &head, &transitions, below).into_response());
    }
    let crumbs = nodes::path(&mut c, head.space).await?;
    drop(c);
    let f = frame(&db, &user, hx, Some(head.space), &path_ids(&crumbs)).await?;
    Ok(v::ticket_page(f, &table, &row, &head, &transitions, &crumbs, below).into_response())
}

#[derive(Deserialize)]
pub struct NewTicket {
    container: Uuid,
    #[serde(default)]
    title: String,
}

/// `POST /ui/tickets`: a new ticket in a space. The client opens it in the side panel.
pub async fn create(db: Db, Form(f): Form<NewTicket>) -> AppResult<Response> {
    let mut c = db.conn().await?;
    let table = tables::tickets_of(&mut c, f.container)
        .await?
        .ok_or(AppError::NotFound)?;
    let mut values = Map::new();
    if let Some(p) = table.primary() {
        values.insert(p.id.to_string(), Value::String(f.title));
    }
    let id = tables::create_row(&mut c, &table, &values).await?;
    let number: i64 = sqlx::query_scalar("select number from ticket where object_id = $1")
        .bind(id)
        .fetch_one(&mut *c)
        .await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({
            "id": id, "number": number, "url": format!("/k/{id}"),
            "panel": format!("/k/{id}?panel=1"),
        })),
    )
        .into_response())
}

/// `GET /ui/board/{space}`: the board, as a fragment for live updates.
pub async fn board(db: Db, Path(space): Path<Uuid>) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    let rights = nodes::my_rights(&mut c, space).await?;
    if rights & 1 == 0 || nodes::get_live(&mut c, space, "space").await?.is_none() {
        return Err(AppError::NotFound);
    }
    let states = tickets::board_states(&mut c, space).await?;
    let cards = tickets::cards(&mut c, space).await?;
    Ok(v::board(space, &states, &cards, rights & 4 != 0))
}

/// `GET /ui/nodes/{id}/state`: the state badge with its transition menu.
pub async fn state(db: Db, Path(id): Path<Uuid>) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    let node: Option<(Option<String>, Option<String>)> = sqlx::query_as(
        "select ws.name, ws.category from object o
         left join workflow_state ws on ws.workflow_id = o.workflow_id and ws.id = o.state_id
         where o.id = $1 and o.deleted_at is null",
    )
    .bind(id)
    .fetch_optional(&mut *c)
    .await?;
    let Some((Some(state), Some(category))) = node else {
        return Err(AppError::NotFound);
    };
    let transitions = nodes::transitions(&mut c, id).await?;
    Ok(crate::views::node::state_widget(
        id,
        &state,
        &category,
        &transitions,
    ))
}

#[derive(Deserialize, Default)]
pub struct MineQuery {
    /// Only the list, for live updates.
    #[serde(default)]
    list: Option<String>,
}

/// `GET /my/tickets`: what is assigned to the caller, across all spaces.
pub async fn mine(
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Query(q): Query<MineQuery>,
) -> AppResult<Response> {
    let cards = tickets::mine(&mut *db.conn().await?, user.id).await?;
    if q.list.is_some() {
        return Ok(v::my_tickets_list(&cards).into_response());
    }
    let f = frame(&db, &user, hx, None, &[]).await?;
    Ok(v::my_tickets_page(f, user.id, &cards).into_response())
}
