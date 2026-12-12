//! References between objects: what a mention or link chip in a document shows, what an
//! embedded view shows, the picker for embedding, and the "Linked from" section.
//!
//! A document stores ids only. Names, titles and views are looked up here under the
//! rights of whoever is looking; what they cannot read is absent, and the page says
//! "No access" in its place.

use crate::db::{AppError, AppResult, Db};
use crate::model::{refs, tables, views};
use axum::Json;
use axum::extract::{Path, Query};
use axum::response::{IntoResponse, Redirect, Response};
use maud::Markup;
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use uuid::Uuid;

#[derive(Deserialize, Default)]
pub struct Ids {
    /// Comma-separated ids.
    #[serde(default)]
    ids: String,
}

/// `GET /ui/refs?ids=`: the readable ones among the given ids, with name or title, kind
/// and address.
pub async fn resolve(db: Db, Query(q): Query<Ids>) -> AppResult<Json<Value>> {
    let ids: Vec<Uuid> = q
        .ids
        .split(',')
        .filter_map(|s| s.trim().parse().ok())
        .take(200)
        .collect();
    let found = refs::resolve(&mut *db.conn().await?, &ids).await?;
    Ok(Json(Value::Array(
        ids.iter()
            .filter_map(|id| found.get(id))
            .map(|r| json!({ "id": r.id, "facet": r.facet, "title": r.title, "url": r.url }))
            .collect(),
    )))
}

/// What an id embedded in a document stands for: a saved view, or the built-in view of a
/// table (its grid) or of a space's tickets (their board).
async fn embedded(c: &mut PgConnection, id: Uuid) -> AppResult<Option<Value>> {
    let (view, table) = match views::get(c, id).await? {
        Some(v) => {
            // A view whose source the viewer cannot read shows nothing.
            let Some(t) = tables::source(c, v.source).await? else {
                return Ok(None);
            };
            (Some(v), t)
        }
        None => match tables::source(c, id).await? {
            Some(t) => (None, t),
            None => return Ok(None),
        },
    };
    let source = refs::resolve(c, &[table.id]).await?;
    let source_title = source
        .get(&table.id)
        .map(|r| r.title.clone())
        .unwrap_or_default();
    let builtin = if table.is_tickets() { "board" } else { "grid" };
    Ok(Some(match view {
        Some(v) => json!({
            "id": v.id, "name": v.name, "renderer": v.renderer, "config": v.config,
            "source": table.id, "source_title": source_title, "tickets": table.is_tickets(),
            "url": super::views::view_url(&table, v.id), "saved": true,
        }),
        None => json!({
            "id": table.id,
            "name": if table.is_tickets() { "Board" } else { "All rows" },
            "renderer": builtin, "config": {},
            "source": table.id, "source_title": source_title, "tickets": table.is_tickets(),
            "url": if table.is_tickets() { format!("/s/{}?tab=tickets", table.id) } else { format!("/t/{}", table.id) },
            "saved": false,
        }),
    }))
}

/// `GET /ui/embed/{id}`: what an embedded view shows; 404 without access.
pub async fn embed(db: Db, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    embedded(&mut *db.conn().await?, id)
        .await?
        .map(Json)
        .ok_or(AppError::NotFound)
}

/// `GET /v/{id}`: a view's permanent address leads to the page of its source.
pub async fn view(db: Db, Path(id): Path<Uuid>) -> AppResult<Response> {
    let e = embedded(&mut *db.conn().await?, id)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(Redirect::to(e["url"].as_str().unwrap_or("/")).into_response())
}

#[derive(Deserialize, Default)]
pub struct SourceQuery {
    #[serde(default)]
    q: String,
}

/// `GET /ui/embed-sources?q=`: the tables and spaces a view can be embedded from.
pub async fn embed_sources(db: Db, Query(q): Query<SourceQuery>) -> AppResult<Json<Value>> {
    let query: String = q.q.trim().chars().take(100).collect();
    let pattern = format!(
        "%{}%",
        query
            .replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    );
    let mut conn = db.conn().await?;
    // The spaces offered are the navigable ones (section 1.3).
    let spaces = crate::model::nodes::navigable_spaces(&mut conn).await?;
    let rows: Vec<(Uuid, String, String)> = sqlx::query_as(
        "select n.id, n.facet, coalesce(n.title, '')
         from node n
         where n.deleted_at is null and n.facet in ('datatable', 'space')
           and coalesce(n.title, '') ilike $1
           and (n.facet <> 'space' or n.id = any($3))
           and not in_templates(n.id)
         order by (n.facet = 'space'), (lower(n.title) = lower($2)) desc,
                  (n.title ilike $2 || '%') desc, lower(n.title), n.id
         limit 12",
    )
    .bind(&pattern)
    .bind(&query)
    .bind(spaces)
    .fetch_all(&mut *conn)
    .await?;
    Ok(Json(Value::Array(
        rows.into_iter()
            .map(|(id, facet, title)| {
                let hint = if facet == "space" {
                    "Tickets of a space"
                } else {
                    "Table"
                };
                json!({ "id": id, "facet": facet, "title": title, "hint": hint })
            })
            .collect(),
    )))
}

/// `GET /ui/embed-views/{source}`: the views of a source that can be embedded: the
/// built-in one first, then the saved ones.
pub async fn embed_views(db: Db, Path(source): Path<Uuid>) -> AppResult<Json<Value>> {
    let mut c = db.conn().await?;
    let table = tables::source(&mut c, source)
        .await?
        .ok_or(AppError::NotFound)?;
    let mut out = vec![if table.is_tickets() {
        json!({ "id": table.id, "name": "Board", "renderer": "board" })
    } else {
        json!({ "id": table.id, "name": "All rows", "renderer": "grid" })
    }];
    for v in views::of_source(&mut c, source).await? {
        out.push(json!({ "id": v.id, "name": v.name, "renderer": v.renderer }));
    }
    Ok(Json(Value::Array(out)))
}

/// The "Linked from" section of an object's page; nothing when nothing links to it.
pub async fn linked_section(c: &mut PgConnection, id: Uuid) -> AppResult<Markup> {
    let links = refs::linked_from(c, id).await?;
    Ok(crate::views::parts::linked_from(&links))
}
