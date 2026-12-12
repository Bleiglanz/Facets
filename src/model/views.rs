//! Views: a saved query plus a renderer over a row source (the rows of a table, or the
//! tickets of a space).
//!
//! `model::viewspec` validates the query and compiles it; this module stores views and
//! runs the compiled queries. Everything runs as the caller, in the request transaction,
//! so rows and aggregates are those row level security lets the caller see.

use crate::db::AppResult;
use crate::model::tables::{self, Key, Table};
pub use crate::model::viewspec::*;
use serde::Serialize;
use serde_json::{Value, json};
use sqlx::{PgConnection, Row};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Saved views
// ---------------------------------------------------------------------------

#[derive(sqlx::FromRow, Debug, Clone, Serialize)]
pub struct View {
    pub id: Uuid,
    pub name: String,
    pub source: Uuid,
    pub renderer: String,
    pub config: Value,
    pub rights: i32,
}

/// The live saved views of a source, oldest first.
pub async fn of_source(conn: &mut PgConnection, source: Uuid) -> AppResult<Vec<View>> {
    Ok(sqlx::query_as(
        "select v.object_id as id, v.name, v.source, v.renderer, v.config, my_rights(v.object_id) as rights
         from saved_view v join object o on o.id = v.object_id
         where v.source = $1 and o.deleted_at is null
         order by v.object_id",
    )
    .bind(source)
    .fetch_all(conn)
    .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<View>> {
    Ok(sqlx::query_as(
        "select v.object_id as id, v.name, v.source, v.renderer, v.config, my_rights(v.object_id) as rights
         from saved_view v join object o on o.id = v.object_id
         where v.object_id = $1 and o.deleted_at is null",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?)
}

/// Saves a new view of `table` (contained in its source).
pub async fn create(
    conn: &mut PgConnection,
    table: &Table,
    name: &str,
    renderer: &str,
    config: &Value,
) -> AppResult<Uuid> {
    let name = clean_name(name)?;
    check_renderer(renderer)?;
    let config = validate(table, config)?.to_json();
    Ok(
        sqlx::query_scalar("select view_create($1, $2, $1, $3, $4, $5)")
            .bind(table.id)
            .bind(name)
            .bind(table.facet_id)
            .bind(renderer)
            .bind(config)
            .fetch_one(conn)
            .await?,
    )
}

pub async fn update(
    conn: &mut PgConnection,
    table: &Table,
    view: &View,
    name: Option<&str>,
    renderer: Option<&str>,
    config: Option<&Value>,
) -> AppResult<()> {
    let name = match name {
        Some(n) => clean_name(n)?,
        None => view.name.clone(),
    };
    let renderer = renderer.unwrap_or(&view.renderer);
    check_renderer(renderer)?;
    let config = match config {
        Some(c) => validate(table, c)?.to_json(),
        None => view.config.clone(),
    };
    sqlx::query("select view_update($1, $2, $3, $4)")
        .bind(view.id)
        .bind(name)
        .bind(renderer)
        .bind(config)
        .execute(conn)
        .await?;
    Ok(())
}

// ---------------------------------------------------------------------------
// Data
// ---------------------------------------------------------------------------

/// The states of the workflow that applies to new rows of the source, in order.
pub async fn states(conn: &mut PgConnection, table: &Table) -> AppResult<Vec<Group>> {
    let rows: Vec<(String, String)> = sqlx::query_as(
        "select name, category from workflow_state
         where workflow_id = workflow_for($1, $2) order by position, id",
    )
    .bind(table.facet_id)
    .bind(table.id)
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(name, category)| Group {
            key: Some(name.clone()),
            label: name,
            category: Some(category),
            color: None,
        })
        .collect())
}

/// The rows of a board: filtered and sorted, with the moves the caller may make.
pub async fn board(conn: &mut PgConnection, table: &Table, spec: &Spec) -> AppResult<Value> {
    let by = spec.group_by.unwrap_or(Key::State);
    let mut q = spec.query();
    q.moves = true;
    // Within a column the cards stand in their manual order.
    q.manual = true;
    let page = tables::rows(conn, table, &q).await?;
    let states = match by {
        Key::State => states(conn, table).await?,
        _ => Vec::new(),
    };
    let groups = groups(table, by, states, &page.data)?;
    Ok(json!({
        "group_by": by.to_json(),
        "groups": groups,
        "rows": page.data,
        "total": page.last_row,
    }))
}

/// The rows of a calendar between two days (inclusive), by the view's date column.
pub async fn calendar(
    conn: &mut PgConnection,
    table: &Table,
    spec: &Spec,
    from: time::Date,
    to: time::Date,
) -> AppResult<Value> {
    let Some(q) = calendar_query(table, spec, from, to)? else {
        return Ok(json!({ "date": null, "rows": [], "total": 0 }));
    };
    let page = tables::rows(conn, table, &q).await?;
    Ok(
        json!({ "date": spec.date, "from": from.to_string(), "to": to.to_string(),
               "rows": page.data, "total": page.last_row }),
    )
}

/// The aggregate of a chart, computed in SQL under the caller's rights.
pub async fn chart(conn: &mut PgConnection, table: &Table, spec: &Spec) -> AppResult<Value> {
    let (Some(c), Some(sql)) = (&spec.chart, chart_sql(table, spec)?) else {
        return Ok(json!({ "type": null, "labels": [], "series": [] }));
    };
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.text)).persistent(false);
    for p in sql.params {
        query = query.bind(p);
    }
    if sql.number {
        let row = query.fetch_one(conn).await?;
        let y: Option<f64> = row.get("y");
        let n: i64 = row.get("n");
        return Ok(json!({ "type": "number", "value": y, "rows": n, "y": sql.y_name }));
    }
    let fetched = query.fetch_all(conn).await?;
    // The series in their own order (options by position, else by name), whichever x
    // they first appear under.
    let mut ranked: Vec<(i64, Option<String>)> =
        fetched.iter().map(|r| (r.get("sr"), r.get("s"))).collect();
    ranked.sort_by_key(|r| r.0);
    ranked.dedup();
    let order = ranked.into_iter().map(|r| r.1).collect();
    let rows = fetched
        .into_iter()
        .map(|r| (r.get("x"), r.get("s"), r.get("y")))
        .collect();
    Ok(with_colors(
        table,
        c,
        chart_data_in(c, &sql.y_name, rows, order),
    ))
}
