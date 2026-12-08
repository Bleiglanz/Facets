//! Views: data for an ad-hoc specification and for a saved view, and saving views.
//!
//! Every query runs in the request transaction as the caller, so what a board, a calendar
//! or a chart shows is what row level security lets the caller see; nothing is cached.

use crate::db::{AppError, AppResult, Db};
use crate::model::{tables, views};
use axum::Json;
use axum::extract::{Path, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Value, json};
use sqlx::PgConnection;
use time::macros::format_description;
use uuid::Uuid;

#[derive(Deserialize, Default)]
pub struct Range {
    /// First and last day of a calendar, `YYYY-MM-DD`.
    #[serde(default)]
    from: Option<String>,
    #[serde(default)]
    to: Option<String>,
    /// For grids: the page.
    #[serde(default)]
    page: Option<i64>,
    #[serde(default)]
    size: Option<i64>,
}

#[derive(Deserialize)]
pub struct AdHoc {
    source: Uuid,
    renderer: String,
    #[serde(default)]
    config: Value,
    #[serde(flatten)]
    range: Range,
}

fn day(s: &Option<String>, what: &str) -> AppResult<time::Date> {
    let s = s
        .as_deref()
        .ok_or_else(|| AppError::BadRequest(format!("a calendar needs \"{what}\"")))?;
    time::Date::parse(s, format_description!("[year]-[month]-[day]"))
        .map_err(|_| AppError::BadRequest(format!("\"{what}\" is not a date")))
}

/// The data of one renderer for a validated specification, with the honesty flag.
async fn data(
    c: &mut PgConnection,
    table: &tables::Table,
    renderer: &str,
    config: &Value,
    range: &Range,
) -> AppResult<Value> {
    let config = if config.is_null() {
        json!({})
    } else {
        config.clone()
    };
    let spec = views::validate(table, &config)?;
    let mut out = match renderer {
        "grid" => {
            let q = tables::RowQuery {
                page: range.page.unwrap_or(1),
                size: range.size.unwrap_or(50),
                sorts: spec.sorts.clone(),
                filters: spec.filters.clone(),
                q: None,
                cap: None,
                moves: false,
            };
            let page = tables::rows(c, table, &q).await?;
            json!({ "rows": page.data, "total": page.last_row, "last_page": page.last_page,
                    "columns": spec.columns })
        }
        "board" => views::board(c, table, &spec).await?,
        "calendar" => {
            let (from, to) = (day(&range.from, "from")?, day(&range.to, "to")?);
            if to < from || (to - from).whole_days() > 62 {
                return Err(AppError::BadRequest(
                    "a calendar shows at most two months".into(),
                ));
            }
            views::calendar(c, table, &spec, from, to).await?
        }
        "chart" => views::chart(c, table, &spec).await?,
        _ => return Err(AppError::BadRequest("unknown renderer".into())),
    };
    out["renderer"] = json!(renderer);
    out["incomplete"] = json!(tables::incomplete(c, table.id).await?);
    Ok(out)
}

/// `POST /api/views/query`: an ad-hoc specification against a source, used while editing.
pub async fn query(db: Db, Json(q): Json<AdHoc>) -> AppResult<Json<Value>> {
    let mut c = db.conn().await?;
    let table = tables::source(&mut c, q.source)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(Json(
        data(&mut c, &table, &q.renderer, &q.config, &q.range).await?,
    ))
}

/// `GET /api/views/{id}/data`: the data of a saved view.
pub async fn saved(
    db: Db,
    Path(id): Path<Uuid>,
    Query(range): Query<Range>,
) -> AppResult<Json<Value>> {
    let mut c = db.conn().await?;
    let view = views::get(&mut c, id).await?.ok_or(AppError::NotFound)?;
    // A view shared with someone who cannot read its source shows nothing.
    let table = tables::source(&mut c, view.source)
        .await?
        .ok_or(AppError::NotFound)?;
    let mut out = data(&mut c, &table, &view.renderer, &view.config, &range).await?;
    out["view"] = json!({ "id": view.id, "name": view.name, "source": view.source,
                          "config": view.config, "rights": view.rights });
    Ok(Json(out))
}

#[derive(Deserialize)]
pub struct NewView {
    source: Uuid,
    name: String,
    renderer: String,
    #[serde(default)]
    config: Option<Value>,
}

/// Where a view of a source is shown.
pub fn view_url(table: &tables::Table, view: Uuid) -> String {
    if table.is_tickets() {
        format!("/s/{}?tab=tickets&view={view}", table.id)
    } else {
        format!("/t/{}?view={view}", table.id)
    }
}

/// `POST /ui/views`: saves a new view of a table or of a space's tickets.
pub async fn create(db: Db, Json(v): Json<NewView>) -> AppResult<Response> {
    let mut c = db.conn().await?;
    let table = tables::source(&mut c, v.source)
        .await?
        .ok_or(AppError::NotFound)?;
    let config = match v.config {
        Some(c) if !c.is_null() => c,
        _ => views::starting_config(&table, &v.renderer),
    };
    let id = views::create(&mut c, &table, &v.name, &v.renderer, &config).await?;
    Ok((
        StatusCode::CREATED,
        Json(json!({ "id": id, "url": view_url(&table, id) })),
    )
        .into_response())
}

#[derive(Deserialize)]
pub struct Change {
    #[serde(default)]
    name: Option<String>,
    #[serde(default)]
    renderer: Option<String>,
    #[serde(default)]
    config: Option<Value>,
}

/// `POST /ui/views/{id}`: renames a view or stores its working state.
pub async fn update(
    db: Db,
    Path(id): Path<Uuid>,
    Json(ch): Json<Change>,
) -> AppResult<Json<Value>> {
    let mut c = db.conn().await?;
    let view = views::get(&mut c, id).await?.ok_or(AppError::NotFound)?;
    let table = tables::source(&mut c, view.source)
        .await?
        .ok_or(AppError::NotFound)?;
    views::update(
        &mut c,
        &table,
        &view,
        ch.name.as_deref(),
        ch.renderer.as_deref(),
        ch.config.as_ref(),
    )
    .await?;
    let view = views::get(&mut c, id).await?.ok_or(AppError::NotFound)?;
    Ok(Json(
        json!({ "id": view.id, "name": view.name, "renderer": view.renderer,
                    "config": view.config, "url": view_url(&table, id) }),
    ))
}
