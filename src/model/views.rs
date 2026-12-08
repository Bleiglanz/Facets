//! Views: a saved query plus a renderer over a row source (the rows of a table, or the
//! tickets of a space).
//!
//! The query is a structured specification and user input throughout. It is validated
//! against the source's catalog (unknown column ids, operators that do not fit the kind
//! and unknown keys are refused with 422) and compiled to SQL whose identifiers come from
//! the catalog only; every value is bound. Everything runs as the caller, in the request
//! transaction, so rows and aggregates are those row level security lets the caller see.

use crate::db::{AppError, AppResult};
use crate::model::tables::{self, Filter, Key, RowData, RowQuery, Table, ident};
use serde::Serialize;
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, Row};
use uuid::Uuid;

pub const RENDERERS: [&str; 4] = ["grid", "board", "calendar", "chart"];
const CHART_TYPES: [&str; 4] = ["bar", "line", "pie", "number"];
const AGGREGATES: [&str; 5] = ["count", "sum", "avg", "min", "max"];
/// The most cards of a board or items of a calendar month.
const MANY: i64 = 500;

#[derive(Debug, Clone, PartialEq)]
pub struct Chart {
    pub kind: String,
    /// Absent for the single number.
    pub x: Option<Key>,
    pub agg: String,
    pub y: Option<i32>,
    pub series: Option<Key>,
}

/// A validated specification.
#[derive(Debug, Clone, Default)]
pub struct Spec {
    pub filters: Vec<Filter>,
    pub sorts: Vec<(Key, bool)>,
    pub columns: Vec<i32>,
    pub group_by: Option<Key>,
    pub date: Option<i32>,
    pub chart: Option<Chart>,
}

fn bad(msg: impl Into<String>) -> AppError {
    AppError::Rule(msg.into())
}

/// A key of this source: a live column of its catalog, or a pseudo-column.
fn key(table: &Table, v: &Value, what: &str) -> AppResult<Key> {
    let k = Key::from_json(v).ok_or_else(|| bad(format!("{what}: unknown column")))?;
    if let Key::Col(id) = k
        && !table.columns.iter().any(|c| c.id == id)
    {
        return Err(bad(format!(
            "{what}: column {id} does not belong to this source"
        )));
    }
    Ok(k)
}

fn column(table: &Table, v: &Value, what: &str) -> AppResult<i32> {
    match key(table, v, what)? {
        Key::Col(id) => Ok(id),
        _ => Err(bad(format!("{what}: a column of the source is needed"))),
    }
}

fn object<'a>(v: &'a Value, what: &str) -> AppResult<&'a Map<String, Value>> {
    v.as_object()
        .ok_or_else(|| bad(format!("{what} must be an object")))
}

fn only(m: &Map<String, Value>, allowed: &[&str], what: &str) -> AppResult<()> {
    match m.keys().find(|k| !allowed.contains(&k.as_str())) {
        Some(k) => Err(bad(format!("{what}: unknown key \"{k}\""))),
        None => Ok(()),
    }
}

fn list<'a>(m: &'a Map<String, Value>, name: &str) -> AppResult<&'a [Value]> {
    match m.get(name) {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) if a.len() <= 50 => Ok(a),
        Some(Value::Array(_)) => Err(bad(format!("{name}: too many entries"))),
        Some(_) => Err(bad(format!("{name} must be a list"))),
    }
}

fn present(m: &Map<String, Value>, name: &str) -> Option<Value> {
    m.get(name).filter(|v| !v.is_null()).cloned()
}

/// A scalar a filter can compare with.
fn scalar(v: Option<&Value>, what: &str) -> AppResult<Option<Value>> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(v @ (Value::String(_) | Value::Number(_) | Value::Bool(_))) => Ok(Some(v.clone())),
        Some(_) => Err(bad(format!(
            "{what}: the value must be text, a number or true/false"
        ))),
    }
}

/// Validates a specification against the catalog of `table`.
pub fn validate(table: &Table, raw: &Value) -> AppResult<Spec> {
    let m = object(raw, "the view configuration")?;
    only(
        m,
        &["filters", "sorts", "columns", "group_by", "date", "chart"],
        "the view configuration",
    )?;
    let mut spec = Spec::default();

    for f in list(m, "filters")? {
        let f = object(f, "a filter")?;
        only(f, &["column", "op", "value", "value2", "label"], "a filter")?;
        let k = key(table, f.get("column").unwrap_or(&Value::Null), "a filter")?;
        let kind = k.kind(table)?;
        let op = f.get("op").and_then(Value::as_str).unwrap_or_default();
        if !tables::ops_of(kind).contains(&op) {
            return Err(bad(format!(
                "a filter: \"{op}\" is not an operator for {kind} columns"
            )));
        }
        let value = scalar(f.get("value"), "a filter")?;
        let value2 = scalar(f.get("value2"), "a filter")?;
        // The values must be of the column's kind (a number for a number, a date for a date).
        let value_kind = if kind == "state" { "text" } else { kind };
        for v in [&value, &value2].into_iter().flatten() {
            tables::value_text(value_kind, v)
                .map_err(|_| bad(format!("a filter: the value does not fit a {kind} column")))?;
        }
        if op == "between" && (value.is_none() || value2.is_none()) {
            return Err(bad("a filter: \"between\" needs two values"));
        }
        let label = match f.get("label") {
            None | Some(Value::Null) => None,
            Some(Value::String(l)) if l.chars().count() <= 200 => Some(l.clone()),
            Some(_) => return Err(bad("a filter: the label must be a short text")),
        };
        spec.filters.push(Filter {
            col: k,
            op: op.to_string(),
            value,
            value2,
            label,
        });
    }

    for s in list(m, "sorts")? {
        let s = object(s, "a sort")?;
        only(s, &["column", "dir"], "a sort")?;
        let k = key(table, s.get("column").unwrap_or(&Value::Null), "a sort")?;
        let asc = match s.get("dir").and_then(Value::as_str) {
            None | Some("asc") => true,
            Some("desc") => false,
            Some(_) => return Err(bad("a sort: the direction is \"asc\" or \"desc\"")),
        };
        spec.sorts.push((k, asc));
    }

    for c in list(m, "columns")? {
        spec.columns.push(column(table, c, "the visible columns")?);
    }

    if let Some(g) = present(m, "group_by") {
        let k = key(table, &g, "group by")?;
        let ok = match k {
            Key::State => true,
            Key::Col(id) => {
                let c = table.column(id)?;
                matches!(c.kind.as_str(), "text" | "boolean" | "relation") && !c.file
            }
            _ => false,
        };
        if !ok {
            return Err(bad(
                "group by: the state, or a text, checkbox or relation column",
            ));
        }
        spec.group_by = Some(k);
    }

    if let Some(d) = present(m, "date") {
        let id = column(table, &d, "the date column")?;
        if !matches!(table.column(id)?.kind.as_str(), "date" | "timestamp") {
            return Err(bad("the date column must be a date column"));
        }
        spec.date = Some(id);
    }

    if let Some(c) = present(m, "chart") {
        let c = object(&c, "the chart")?;
        only(c, &["type", "x", "y", "series"], "the chart")?;
        let kind = c.get("type").and_then(Value::as_str).unwrap_or_default();
        if !CHART_TYPES.contains(&kind) {
            return Err(bad("the chart: the type is bar, line, pie or number"));
        }
        let x = match present(c, "x") {
            Some(x) => Some(key(table, &x, "the chart's x")?),
            None => None,
        };
        if x.is_none() && kind != "number" {
            return Err(bad("the chart needs a column for x"));
        }
        if let Some(Key::Col(id)) = x
            && table.column(id)?.kind == "richtext"
        {
            return Err(bad("the chart's x cannot be a rich-text column"));
        }
        let (agg, y) = match present(c, "y") {
            None => ("count".to_string(), None),
            Some(y) => {
                let y = object(&y, "the chart's y")?;
                only(y, &["agg", "column"], "the chart's y")?;
                let agg = y.get("agg").and_then(Value::as_str).unwrap_or("count");
                if !AGGREGATES.contains(&agg) {
                    return Err(bad("the chart's y: count, sum, avg, min or max"));
                }
                let col = match present(y, "column") {
                    Some(v) => Some(column(table, &v, "the chart's y")?),
                    None => None,
                };
                if agg == "count" {
                    (agg.to_string(), None)
                } else {
                    let id =
                        col.ok_or_else(|| bad(format!("the chart's y: {agg} needs a column")))?;
                    if !matches!(table.column(id)?.kind.as_str(), "integer" | "numeric") {
                        return Err(bad(format!("the chart's y: {agg} needs a number column")));
                    }
                    (agg.to_string(), Some(id))
                }
            }
        };
        let series = match present(c, "series") {
            Some(s) => {
                let k = key(table, &s, "the chart's series")?;
                if let Key::Col(id) = k
                    && table.column(id)?.kind == "richtext"
                {
                    return Err(bad("the chart's series cannot be a rich-text column"));
                }
                Some(k)
            }
            None => None,
        };
        spec.chart = Some(Chart {
            kind: kind.to_string(),
            x: if kind == "number" { None } else { x },
            agg,
            y,
            series: if kind == "number" || kind == "pie" {
                None
            } else {
                series
            },
        });
    }
    Ok(spec)
}

impl Spec {
    /// The canonical JSON form, as it is stored.
    pub fn to_json(&self) -> Value {
        let mut m = Map::new();
        if !self.filters.is_empty() {
            m.insert(
                "filters".into(),
                self.filters
                    .iter()
                    .map(|f| {
                        let mut o = Map::new();
                        o.insert("column".into(), f.col.to_json());
                        o.insert("op".into(), json!(f.op));
                        if let Some(v) = &f.value {
                            o.insert("value".into(), v.clone());
                        }
                        if let Some(v) = &f.value2 {
                            o.insert("value2".into(), v.clone());
                        }
                        if let Some(l) = &f.label {
                            o.insert("label".into(), json!(l));
                        }
                        Value::Object(o)
                    })
                    .collect(),
            );
        }
        if !self.sorts.is_empty() {
            m.insert(
                "sorts".into(),
                self.sorts
                    .iter()
                    .map(|(k, asc)| json!({"column": k.to_json(), "dir": if *asc { "asc" } else { "desc" }}))
                    .collect(),
            );
        }
        if !self.columns.is_empty() {
            m.insert("columns".into(), json!(self.columns));
        }
        if let Some(g) = self.group_by {
            m.insert("group_by".into(), g.to_json());
        }
        if let Some(d) = self.date {
            m.insert("date".into(), json!(d));
        }
        if let Some(c) = &self.chart {
            m.insert(
                "chart".into(),
                json!({
                    "type": c.kind,
                    "x": c.x.map(Key::to_json),
                    "y": {"agg": c.agg, "column": c.y},
                    "series": c.series.map(Key::to_json),
                }),
            );
        }
        Value::Object(m)
    }

    fn query(&self) -> RowQuery {
        RowQuery {
            page: 1,
            size: MANY,
            sorts: self.sorts.clone(),
            filters: self.filters.clone(),
            q: None,
            cap: Some(MANY),
            moves: false,
        }
    }
}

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

fn clean_name(name: &str) -> AppResult<String> {
    let n = name.trim();
    if n.is_empty() {
        return Err(bad("The view needs a name"));
    }
    if n.chars().count() > 80 {
        return Err(bad("The name is too long (80 characters at most)"));
    }
    Ok(n.to_string())
}

fn check_renderer(r: &str) -> AppResult<()> {
    if RENDERERS.contains(&r) {
        Ok(())
    } else {
        Err(AppError::BadRequest("unknown renderer".into()))
    }
}

/// A sensible start for a new view of a renderer: the first fitting columns.
pub fn starting_config(table: &Table, renderer: &str) -> Value {
    let first = |kinds: &[&str]| {
        table
            .columns
            .iter()
            .find(|c| kinds.contains(&c.kind.as_str()) && !c.primary && !c.file)
            .map(|c| c.id)
    };
    // What a board groups by and a chart counts by: the state where there is a workflow
    // for sure (tickets), otherwise the first column that can group.
    let group = if table.is_tickets() {
        Some(json!("state"))
    } else {
        table
            .columns
            .iter()
            .find(|c| {
                matches!(c.kind.as_str(), "text" | "boolean" | "relation") && !c.primary && !c.file
            })
            .map(|c| json!(c.id))
    };
    match renderer {
        "board" => match group {
            Some(g) => json!({ "group_by": g }),
            None => json!({}),
        },
        "calendar" => match first(&["date", "timestamp"]) {
            Some(d) => json!({ "date": d }),
            None => json!({}),
        },
        "chart" => {
            let x = group.or_else(|| table.primary().map(|c| json!(c.id)));
            json!({ "chart": { "type": "bar", "x": x, "y": { "agg": "count" } } })
        }
        _ => json!({}),
    }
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

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Group {
    /// The value rows of this group have: a state name, a text, "true"/"false", an id; null
    /// for rows without a value.
    pub key: Option<String>,
    pub label: String,
    /// For states: open, active or done.
    pub category: Option<String>,
}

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
        })
        .collect())
}

/// The columns of a board: every value a card can be dragged to.
async fn groups(
    conn: &mut PgConnection,
    table: &Table,
    by: Key,
    rows: &[RowData],
) -> AppResult<Vec<Group>> {
    let plain = |key: Option<String>, label: String| Group {
        key,
        label,
        category: None,
    };
    match by {
        Key::State => {
            let mut g = states(conn, table).await?;
            // Rows still in a state of an earlier workflow keep a column of their own.
            for r in rows {
                if let Some(s) = r.meta.get("state").and_then(Value::as_str)
                    && !g.iter().any(|x| x.key.as_deref() == Some(s))
                {
                    g.push(Group {
                        key: Some(s.to_string()),
                        label: s.to_string(),
                        category: r
                            .meta
                            .get("category")
                            .and_then(Value::as_str)
                            .map(str::to_string),
                    });
                }
            }
            Ok(g)
        }
        Key::Col(id) => {
            let c = table.column(id)?;
            let field = id.to_string();
            let mut g = Vec::new();
            match c.kind.as_str() {
                "boolean" => {
                    g.push(plain(Some("true".into()), "Yes".into()));
                    g.push(plain(Some("false".into()), "No".into()));
                    return Ok(g);
                }
                "relation" => {
                    for r in rows {
                        let Some(v) = r.relations.get(&field).filter(|v| !v.is_null()) else {
                            continue;
                        };
                        let Some(id) = v.get("id").and_then(Value::as_str) else {
                            continue;
                        };
                        if !g.iter().any(|x: &Group| x.key.as_deref() == Some(id)) {
                            let title = v.get("title").and_then(Value::as_str).unwrap_or("");
                            let label = if v.get("access").and_then(Value::as_bool) == Some(false) {
                                "No access"
                            } else if title.is_empty() {
                                "Untitled"
                            } else {
                                title
                            };
                            g.push(plain(Some(id.to_string()), label.to_string()));
                        }
                    }
                    g.sort_by_key(|x| x.label.to_lowercase());
                }
                _ => {
                    for choice in &c.choices {
                        g.push(plain(Some(choice.clone()), choice.clone()));
                    }
                    let mut seen: Vec<String> = Vec::new();
                    for r in rows {
                        if let Some(v) = r.cells.get(&field).and_then(Value::as_str)
                            && !v.is_empty()
                            && !c.choices.iter().any(|x| x == v)
                            && !seen.iter().any(|x| x == v)
                        {
                            seen.push(v.to_string());
                        }
                    }
                    seen.sort_by_key(|x| x.to_lowercase());
                    g.extend(seen.into_iter().map(|v| plain(Some(v.clone()), v)));
                }
            }
            if c.choices.is_empty() {
                g.insert(0, plain(None, format!("No {}", c.name.to_lowercase())));
            }
            Ok(g)
        }
        _ => Err(bad(
            "group by: the state, or a text, checkbox or relation column",
        )),
    }
}

/// The rows of a board: filtered and sorted, with the moves the caller may make.
pub async fn board(conn: &mut PgConnection, table: &Table, spec: &Spec) -> AppResult<Value> {
    let by = spec.group_by.unwrap_or(Key::State);
    let mut q = spec.query();
    q.moves = true;
    let page = tables::rows(conn, table, &q).await?;
    let groups = groups(conn, table, by, &page.data).await?;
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
    let Some(date) = spec.date else {
        return Ok(json!({ "date": null, "rows": [], "total": 0 }));
    };
    let kind = table.column(date)?.kind.clone();
    let mut q = spec.query();
    // A timestamp belongs to the day it starts on, in UTC.
    let (a, b) = if kind == "timestamp" {
        (
            format!("{from}T00:00:00Z"),
            format!("{}T00:00:00Z", to.next_day().unwrap_or(to)),
        )
    } else {
        (from.to_string(), to.to_string())
    };
    q.filters.push(Filter {
        col: Key::Col(date),
        op: "between".into(),
        value: Some(json!(a)),
        value2: Some(json!(b)),
        label: None,
    });
    q.sorts.insert(0, (Key::Col(date), true));
    let page = tables::rows(conn, table, &q).await?;
    Ok(
        json!({ "date": date, "from": from.to_string(), "to": to.to_string(),
               "rows": page.data, "total": page.last_row }),
    )
}

/// The label expression of a key for grouping in a chart, and what orders it.
async fn label_expr(conn: &mut PgConnection, table: &Table, k: Key) -> AppResult<(String, String)> {
    Ok(match k {
        Key::State => ("ws.name".into(), "min(ws.position)".into()),
        Key::CreatedAt => (
            "to_char(o.created_at at time zone 'UTC', 'YYYY-MM-DD')".into(),
            "1".into(),
        ),
        Key::CreatedBy => (
            "(select p.name from principal p where p.object_id = o.created_by)".into(),
            "1".into(),
        ),
        Key::Col(id) => {
            let c = table.column(id)?;
            let col = format!("r.{}", ident(&c.pg_name)?);
            let e = match c.kind.as_str() {
                "relation" => match c.target_facet {
                    Some(tf) => {
                        let (tt, tp) = tables::target_info(conn, tf).await?;
                        match tp {
                            // Unreadable targets are one group, without a name.
                            Some(p) => format!(
                                "case when {col} is null then null else coalesce(
                                   (select t.{} from {} t join object ot on ot.id = t.object_id
                                    where t.object_id = {col} and ot.deleted_at is null), 'No access') end",
                                ident(&p)?,
                                ident(&tt)?
                            ),
                            None => format!("{col}::text"),
                        }
                    }
                    None => format!("{col}::text"),
                },
                "boolean" => format!("case when coalesce({col}, false) then 'Yes' else 'No' end"),
                "timestamp" => format!("to_char({col} at time zone 'UTC', 'YYYY-MM-DD')"),
                "text" => format!("nullif({col}, '')"),
                _ => format!("{col}::text"),
            };
            let order = match c.kind.as_str() {
                "integer" | "numeric" => format!("min({col})"),
                _ => "1".into(),
            };
            (e, order)
        }
    })
}

/// The aggregate of a chart, computed in SQL under the caller's rights.
pub async fn chart(conn: &mut PgConnection, table: &Table, spec: &Spec) -> AppResult<Value> {
    let Some(c) = &spec.chart else {
        return Ok(json!({ "type": null, "labels": [], "series": [] }));
    };
    let agg = match (c.agg.as_str(), c.y) {
        ("count", _) => "count(*)::float8".to_string(),
        (a @ ("sum" | "avg" | "min" | "max"), Some(y)) => {
            format!("{a}(r.{})::float8", ident(&table.column(y)?.pg_name)?)
        }
        _ => return Err(bad("the chart's y needs a column")),
    };
    let q = spec.query();
    let (wh, params) = tables::where_sql(table, &q)?;
    let t = ident(&table.pg_table)?;
    let from = format!(
        "from {t} r join object o on o.id = r.object_id {} where {wh}",
        tables::STATE_JOIN
    );
    let y_name = match (c.agg.as_str(), c.y) {
        ("count", _) => format!(
            "Number of {}",
            if table.is_tickets() {
                "tickets"
            } else {
                "rows"
            }
        ),
        (a, Some(y)) => format!(
            "{} of {}",
            match a {
                "sum" => "Sum",
                "avg" => "Average",
                "min" => "Minimum",
                _ => "Maximum",
            },
            table.column(y)?.name
        ),
        _ => String::new(),
    };

    let Some(x) = c.x else {
        // The single number.
        let sql = format!("select {agg} as y, count(*) as n {from}");
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).persistent(false);
        for p in params {
            query = query.bind(p);
        }
        let row = query.fetch_one(conn).await?;
        let y: Option<f64> = row.get("y");
        let n: i64 = row.get("n");
        return Ok(json!({ "type": "number", "value": y, "rows": n, "y": y_name }));
    };

    let (xe, xo) = label_expr(conn, table, x).await?;
    let (se, so) = match c.series {
        Some(s) => {
            let (e, o) = label_expr(conn, table, s).await?;
            (e, o)
        }
        None => ("null::text".into(), "1".into()),
    };
    let sql = format!(
        "select {xe} as x, {se} as s, {agg} as y, {xo} as xo, {so} as so {from}
         group by 1, 2 order by xo nulls last, x nulls last, so nulls last, s nulls last limit 2000"
    );
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql)).persistent(false);
    for p in params {
        query = query.bind(p);
    }
    let rows = query.fetch_all(conn).await?;
    let mut labels: Vec<Option<String>> = Vec::new();
    let mut names: Vec<Option<String>> = Vec::new();
    let mut cells: Vec<(usize, usize, Option<f64>)> = Vec::new();
    for r in rows {
        let x: Option<String> = r.get("x");
        let s: Option<String> = r.get("s");
        let y: Option<f64> = r.get("y");
        let xi = labels.iter().position(|l| *l == x).unwrap_or_else(|| {
            labels.push(x.clone());
            labels.len() - 1
        });
        let si = names.iter().position(|n| *n == s).unwrap_or_else(|| {
            names.push(s.clone());
            names.len() - 1
        });
        cells.push((xi, si, y));
    }
    let series: Vec<Value> = names
        .iter()
        .enumerate()
        .map(|(si, name)| {
            let mut data: Vec<Option<f64>> = vec![None; labels.len()];
            for (xi, s, y) in &cells {
                if *s == si {
                    data[*xi] = *y;
                }
            }
            json!({
                "name": match (name, c.series) {
                    (Some(n), _) => n.clone(),
                    (None, Some(_)) => "(empty)".to_string(),
                    (None, None) => y_name.clone(),
                },
                "data": data,
            })
        })
        .collect();
    Ok(json!({
        "type": c.kind,
        "labels": labels.iter().map(|l| l.clone().unwrap_or_else(|| "(empty)".into())).collect::<Vec<_>>(),
        "series": series,
        "y": y_name,
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tables::Column;

    fn col(id: i32, kind: &str) -> Column {
        Column {
            id,
            name: format!("C{id}"),
            pg_name: format!("c_{id}"),
            kind: kind.into(),
            target: None,
            target_name: None,
            target_facet: None,
            file: false,
            people: false,
            choices: vec![],
            primary: id == 1,
        }
    }

    fn table() -> Table {
        Table {
            id: Uuid::nil(),
            name: "T".into(),
            container_id: None,
            facet_id: 1,
            pg_table: "row_1".into(),
            rights: 7,
            columns: vec![
                col(1, "text"),
                col(2, "integer"),
                col(3, "date"),
                col(4, "boolean"),
                col(5, "richtext"),
                col(6, "relation"),
            ],
            scope: None,
        }
    }

    fn err(v: Value) -> String {
        match validate(&table(), &v) {
            Err(AppError::Rule(m)) => m,
            other => panic!("expected a refusal, got {other:?}"),
        }
    }

    #[test]
    fn a_full_specification_is_accepted_and_stored_in_one_form() {
        let v = json!({
            "filters": [{"column": 1, "op": "contains", "value": "acme"},
                        {"column": "state", "op": "is", "value": "open"},
                        {"column": 2, "op": "between", "value": 1, "value2": "9"}],
            "sorts": [{"column": 2, "dir": "desc"}, {"column": "created_at"}],
            "columns": [1, 2, 3],
            "group_by": "state",
            "date": 3,
            "chart": {"type": "bar", "x": 1, "y": {"agg": "sum", "column": 2}, "series": null},
        });
        let s = validate(&table(), &v).unwrap();
        assert_eq!(s.filters.len(), 3);
        assert_eq!(s.sorts, vec![(Key::Col(2), false), (Key::CreatedAt, true)]);
        assert_eq!(s.group_by, Some(Key::State));
        let again = validate(&table(), &s.to_json()).unwrap();
        assert_eq!(again.to_json(), s.to_json());
        assert!(validate(&table(), &json!({})).is_ok());
    }

    #[test]
    fn foreign_columns_wrong_operators_and_unknown_keys_are_refused() {
        assert!(
            err(json!({"filters": [{"column": 99, "op": "contains", "value": "x"}]}))
                .contains("does not belong")
        );
        assert!(
            err(json!({"filters": [{"column": "name; drop table x", "op": "contains"}]}))
                .contains("unknown column")
        );
        assert!(
            err(json!({"filters": [{"column": 2, "op": "contains", "value": "x"}]}))
                .contains("not an operator")
        );
        assert!(
            err(json!({"filters": [{"column": 1, "op": "; delete", "value": "x"}]}))
                .contains("not an operator")
        );
        assert!(
            err(json!({"filters": [{"column": 2, "op": "=", "value": "abc"}]}))
                .contains("does not fit")
        );
        assert!(
            err(json!({"filters": [{"column": 2, "op": "=", "value": {"a": 1}}]}))
                .contains("must be text")
        );
        assert!(
            err(json!({"filters": [{"column": 2, "op": "between", "value": 1}]}))
                .contains("two values")
        );
        assert!(err(json!({"sorts": [{"column": 1, "dir": "sideways"}]})).contains("direction"));
        assert!(err(json!({"sorts": [{"column": 77}]})).contains("does not belong"));
        assert!(err(json!({"columns": [1, "state"]})).contains("a column of the source"));
        assert!(err(json!({"group_by": 2})).contains("group by"));
        assert!(err(json!({"group_by": "created_at"})).contains("group by"));
        assert!(err(json!({"date": 1})).contains("date column"));
        assert!(err(json!({"sql": "select 1"})).contains("unknown key"));
        assert!(err(json!({"chart": {"type": "radar", "x": 1}})).contains("type"));
        assert!(err(json!({"chart": {"type": "bar"}})).contains("needs a column for x"));
        assert!(err(json!({"chart": {"type": "bar", "x": 5}})).contains("rich-text"));
        assert!(
            err(json!({"chart": {"type": "bar", "x": 1, "y": {"agg": "median"}}}))
                .contains("count, sum")
        );
        assert!(
            err(json!({"chart": {"type": "bar", "x": 1, "y": {"agg": "sum"}}}))
                .contains("needs a column")
        );
        assert!(
            err(json!({"chart": {"type": "bar", "x": 1, "y": {"agg": "sum", "column": 1}}}))
                .contains("number column")
        );
        assert!(err(json!([1, 2])).contains("must be an object"));
    }
}
