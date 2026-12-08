//! The JSON API for the grid: `/api/tables/…` and `/api/columns/…`.

use crate::auth::CurrentUser;
use crate::db::{AppError, AppResult, Db};
use crate::model::{nodes, tables};
use crate::server::AppState;
use axum::Json;
use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use serde_json::{Map, Value, json};
use uuid::Uuid;

async fn table(db: &Db, id: Uuid) -> AppResult<tables::Table> {
    // A user table, or the tickets of a space: both are row sources.
    tables::source(&mut *db.conn().await?, id)
        .await?
        .ok_or(AppError::NotFound)
}

pub async fn schema(db: Db, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    let t = table(&db, id).await?;
    let mut c = db.conn().await?;
    let incomplete = tables::incomplete(&mut c, id).await?;
    // The states new rows of this source can be in; empty without a workflow.
    let states = crate::model::views::states(&mut c, &t).await?;
    Ok(Json(json!({
        "id": t.id,
        "name": t.name,
        "columns": t.columns,
        "primary": t.primary().map(|c| c.id),
        "rights": t.rights,
        "tickets": t.is_tickets(),
        "states": states,
        "incomplete": incomplete,
    })))
}

#[derive(Deserialize, Default)]
pub struct RowsQuery {
    #[serde(default)]
    page: Option<i64>,
    #[serde(default)]
    size: Option<i64>,
    /// Column id (or pseudo-column) to sort by.
    #[serde(default)]
    sort: Option<tables::Key>,
    /// "asc" or "desc".
    #[serde(default)]
    dir: Option<String>,
    /// JSON array of {col, op, value, value2}.
    #[serde(default)]
    filters: Option<String>,
    #[serde(default)]
    q: Option<String>,
    /// JSON array of {column, dir}: several sorts, in place of `sort` and `dir`.
    #[serde(default)]
    sorts: Option<String>,
}

#[derive(Deserialize)]
struct SortParam {
    column: tables::Key,
    #[serde(default)]
    dir: Option<String>,
}

pub async fn rows(
    db: Db,
    Path(id): Path<Uuid>,
    Query(q): Query<RowsQuery>,
) -> AppResult<Json<Value>> {
    let t = table(&db, id).await?;
    let filters: Vec<tables::Filter> = match q.filters.as_deref().filter(|f| !f.trim().is_empty()) {
        Some(f) => serde_json::from_str(f)
            .map_err(|e| AppError::BadRequest(format!("invalid filters: {e}")))?,
        None => Vec::new(),
    };
    let rq = tables::RowQuery {
        page: q.page.unwrap_or(1),
        size: q.size.unwrap_or(50),
        sorts: match q.sorts.as_deref().filter(|f| !f.trim().is_empty()) {
            Some(f) => serde_json::from_str::<Vec<SortParam>>(f)
                .map_err(|e| AppError::BadRequest(format!("invalid sorts: {e}")))?
                .into_iter()
                .take(8)
                .map(|s| (s.column, s.dir.as_deref() != Some("desc")))
                .collect(),
            None => q
                .sort
                .map(|c| (c, q.dir.as_deref() != Some("desc")))
                .into_iter()
                .collect(),
        },
        filters,
        q: q.q,
        cap: None,
        moves: false,
    };
    let mut conn = db.conn().await?;
    let page = tables::rows(&mut conn, &t, &rq).await?;
    let incomplete = tables::incomplete(&mut conn, id).await?;
    let mut v = serde_json::to_value(page).map_err(|e| AppError::Internal(e.into()))?;
    v["incomplete"] = json!(incomplete);
    Ok(Json(v))
}

pub async fn row(db: Db, Path((id, row)): Path<(Uuid, Uuid)>) -> AppResult<Json<Value>> {
    let t = table(&db, id).await?;
    let r = tables::row(&mut *db.conn().await?, &t, row)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(Json(
        serde_json::to_value(r).map_err(|e| AppError::Internal(e.into()))?,
    ))
}

pub async fn create_row(
    db: Db,
    Path(id): Path<Uuid>,
    body: Option<Json<Map<String, Value>>>,
) -> AppResult<Response> {
    let t = table(&db, id).await?;
    let values = body.map(|Json(m)| m).unwrap_or_default();
    let mut conn = db.conn().await?;
    let row_id = tables::create_row(&mut conn, &t, &values).await?;
    let r = tables::row(&mut conn, &t, row_id)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok((StatusCode::CREATED, Json(r)).into_response())
}

pub async fn update_row(
    db: Db,
    Path((id, row)): Path<(Uuid, Uuid)>,
    Json(values): Json<Map<String, Value>>,
) -> AppResult<Json<Value>> {
    let t = table(&db, id).await?;
    let mut conn = db.conn().await?;
    tables::update_cells(&mut conn, &t, row, &values).await?;
    let r = tables::row(&mut conn, &t, row)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(Json(
        serde_json::to_value(r).map_err(|e| AppError::Internal(e.into()))?,
    ))
}

pub async fn delete_row(db: Db, Path((id, row)): Path<(Uuid, Uuid)>) -> AppResult<StatusCode> {
    let t = table(&db, id).await?;
    let mut conn = db.conn().await?;
    let inside = if t.is_tickets() {
        tables::row(&mut conn, &t, row).await?.is_some()
    } else {
        tables::table_of_row(&mut conn, row).await? == Some(t.id)
    };
    if !inside {
        return Err(AppError::NotFound);
    }
    nodes::delete(&mut conn, row).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct NewColumn {
    name: String,
    kind: String,
    #[serde(default)]
    target: Option<Uuid>,
}

pub async fn add_column(
    State(st): State<AppState>,
    db: Db,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Json(c): Json<NewColumn>,
) -> AppResult<Response> {
    // A schema change: its own short transaction (see `Db::fresh`).
    db.fresh(&st.pool, user.id).await?;
    let t = table(&db, id).await?;
    let col = tables::add_column(&mut *db.conn().await?, &t, &c.name, &c.kind, c.target).await?;
    Ok((StatusCode::CREATED, Json(json!({ "id": col }))).into_response())
}

#[derive(Deserialize)]
pub struct RenameColumn {
    name: String,
}

pub async fn rename_column(
    State(st): State<AppState>,
    db: Db,
    user: CurrentUser,
    Path(col): Path<i32>,
    Json(c): Json<RenameColumn>,
) -> AppResult<StatusCode> {
    db.fresh(&st.pool, user.id).await?;
    tables::rename_column(&mut *db.conn().await?, col, &c.name).await?;
    Ok(StatusCode::NO_CONTENT)
}

pub async fn drop_column(
    State(st): State<AppState>,
    db: Db,
    user: CurrentUser,
    Path(col): Path<i32>,
) -> AppResult<StatusCode> {
    db.fresh(&st.pool, user.id).await?;
    tables::drop_column(&mut *db.conn().await?, col).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
pub struct LookupQuery {
    column: i32,
    #[serde(default)]
    q: String,
    /// For a file column: the row whose attached files are offered.
    #[serde(default)]
    row: Option<Uuid>,
}

pub async fn lookup(
    db: Db,
    Path(id): Path<Uuid>,
    Query(q): Query<LookupQuery>,
) -> AppResult<Json<Value>> {
    let t = table(&db, id).await?;
    Ok(Json(
        tables::lookup(&mut *db.conn().await?, &t, q.column, &q.q, q.row).await?,
    ))
}

/// Tables the caller can link to (relation target picker).
pub async fn tables_list(db: Db) -> AppResult<Json<Value>> {
    let list = tables::readable_tables(&mut *db.conn().await?).await?;
    Ok(Json(Value::Array(
        list.into_iter()
            .map(|(id, name)| json!({ "id": id, "name": name }))
            .collect(),
    )))
}
