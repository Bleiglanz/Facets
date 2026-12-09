//! The view specification compiler: a view's saved query is validated against the catalog
//! of its source and compiled to SQL, without the database.
//!
//! The specification is user input throughout. Unknown column ids, operators that do not
//! fit the kind and unknown keys are refused; the SQL takes its identifiers from the
//! catalog passed in only, and every value is bound. `model::views` runs what is built
//! here, as the caller.

use crate::db::{AppError, AppResult};
use crate::model::rowsql::{
    self as tables, Filter, Key, RowData, RowQuery, STATE_JOIN, Table, ident, where_sql,
};
use serde::Serialize;
use serde_json::{Map, Value, json};

pub const RENDERERS: [&str; 4] = ["grid", "board", "calendar", "chart"];
const CHART_TYPES: [&str; 4] = ["bar", "line", "pie", "number"];
const AGGREGATES: [&str; 5] = ["count", "sum", "avg", "min", "max"];
/// The most cards of a board or items of a calendar month.
pub(crate) const MANY: i64 = 500;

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
    if raw.to_string().len() > MAX_SPEC_BYTES {
        return Err(bad("the view configuration is too large"));
    }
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

    /// The row query of a board, a calendar or a chart: the view's filters and sorts.
    pub(crate) fn query(&self) -> RowQuery {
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

pub(crate) fn clean_name(name: &str) -> AppResult<String> {
    let n = name.trim();
    if n.is_empty() {
        return Err(bad("The view needs a name"));
    }
    if n.chars().count() > 80 {
        return Err(bad("The name is too long (80 characters at most)"));
    }
    Ok(n.to_string())
}

pub(crate) fn check_renderer(r: &str) -> AppResult<()> {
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

#[derive(Serialize, Debug, Clone, PartialEq)]
pub struct Group {
    /// The value rows of this group have: a state name, a text, "true"/"false", an id; null
    /// for rows without a value.
    pub key: Option<String>,
    pub label: String,
    /// For states: open, active or done.
    pub category: Option<String>,
}

/// The columns of a board: every value a card can be dragged to.
/// `states` are the states of the workflow that applies to new rows, in order.
pub(crate) fn groups(
    table: &Table,
    by: Key,
    states: Vec<Group>,
    rows: &[RowData],
) -> AppResult<Vec<Group>> {
    let plain = |key: Option<String>, label: String| Group {
        key,
        label,
        category: None,
    };
    match by {
        Key::State => {
            let mut g = states;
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

/// The label expression of a key for grouping in a chart, and what orders it.
fn label_expr(table: &Table, k: Key) -> AppResult<(String, String)> {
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
                "relation" => match (&c.target_table, &c.target_primary) {
                    // Unreadable targets are one group, without a name.
                    (Some(tt), Some(p)) => format!(
                        "case when {col} is null then null else coalesce(
                                   (select t.{} from {} t join object ot on ot.id = t.object_id
                                    where t.object_id = {col} and ot.deleted_at is null), 'No access') end",
                        ident(p)?,
                        ident(tt)?
                    ),
                    _ => format!("{col}::text"),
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

/// The row query of a calendar between two days (inclusive): the view's own filters, the
/// date column inside the range, and the date first in the order. None without a date
/// column. A timestamp belongs to the day it starts on, in UTC.
pub(crate) fn calendar_query(
    table: &Table,
    spec: &Spec,
    from: time::Date,
    to: time::Date,
) -> AppResult<Option<RowQuery>> {
    let Some(date) = spec.date else {
        return Ok(None);
    };
    let kind = table.column(date)?.kind.as_str();
    let mut q = spec.query();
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
    Ok(Some(q))
}

/// The first and last day of a calendar request: at most two months.
pub fn calendar_range(from: Option<&str>, to: Option<&str>) -> AppResult<(time::Date, time::Date)> {
    let day = |s: Option<&str>, what: &str| -> AppResult<time::Date> {
        let s = s.ok_or_else(|| AppError::BadRequest(format!("a calendar needs \"{what}\"")))?;
        time::Date::parse(s, time::macros::format_description!("[year]-[month]-[day]"))
            .map_err(|_| AppError::BadRequest(format!("\"{what}\" is not a date")))
    };
    let (from, to) = (day(from, "from")?, day(to, "to")?);
    if to < from || (to - from).whole_days() > 62 {
        return Err(AppError::BadRequest(
            "a calendar shows at most two months".into(),
        ));
    }
    Ok((from, to))
}

/// The aggregate query of a chart, ready to run under the caller's rights.
#[derive(Debug)]
pub(crate) struct ChartSql {
    pub(crate) text: String,
    pub(crate) params: Vec<Option<String>>,
    /// What the y axis counts, for the legend.
    pub(crate) y_name: String,
    /// The single number: one row `(y, n)` instead of `(x, s, y)` rows.
    pub(crate) number: bool,
}

/// Compiles the chart of a specification; None when it has none.
pub(crate) fn chart_sql(table: &Table, spec: &Spec) -> AppResult<Option<ChartSql>> {
    let Some(c) = &spec.chart else {
        return Ok(None);
    };
    let agg = match (c.agg.as_str(), c.y) {
        ("count", _) => "count(*)::float8".to_string(),
        (a @ ("sum" | "avg" | "min" | "max"), Some(y)) => {
            format!("{a}(r.{})::float8", ident(&table.column(y)?.pg_name)?)
        }
        _ => return Err(bad("the chart's y needs a column")),
    };
    let q = spec.query();
    let (wh, params) = where_sql(table, &q)?;
    let t = ident(&table.pg_table)?;
    let from = format!("from {t} r join object o on o.id = r.object_id {STATE_JOIN} where {wh}");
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
        return Ok(Some(ChartSql {
            text: format!("select {agg} as y, count(*) as n {from}"),
            params,
            y_name,
            number: true,
        }));
    };
    let (xe, xo) = label_expr(table, x)?;
    let (se, so) = match c.series {
        Some(s) => label_expr(table, s)?,
        None => ("null::text".into(), "1".into()),
    };
    Ok(Some(ChartSql {
        text: format!(
            "select {xe} as x, {se} as s, {agg} as y, {xo} as xo, {so} as so {from}
         group by 1, 2 order by xo nulls last, x nulls last, so nulls last, s nulls last limit 2000"
        ),
        params,
        y_name,
        number: false,
    }))
}

/// One `(x, series, y)` row of a chart's aggregate.
pub(crate) type ChartRow = (Option<String>, Option<String>, Option<f64>);

/// Arranges the aggregate rows as labels and one data list per series, in the order the
/// rows arrive. Rows without a value are "(empty)".
pub(crate) fn chart_data(chart: &Chart, y_name: &str, rows: Vec<ChartRow>) -> Value {
    let mut labels: Vec<Option<String>> = Vec::new();
    let mut names: Vec<Option<String>> = Vec::new();
    let mut cells: Vec<(usize, usize, Option<f64>)> = Vec::new();
    for (x, s, y) in rows {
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
                "name": match (name, chart.series) {
                    (Some(n), _) => n.clone(),
                    (None, Some(_)) => "(empty)".to_string(),
                    (None, None) => y_name.to_string(),
                },
                "data": data,
            })
        })
        .collect();
    json!({
        "type": chart.kind,
        "labels": labels.iter().map(|l| l.clone().unwrap_or_else(|| "(empty)".into())).collect::<Vec<_>>(),
        "series": series,
        "y": y_name,
    })
}

/// The largest specification accepted, as JSON text.
pub const MAX_SPEC_BYTES: usize = 64 * 1024;

#[cfg(test)]
#[path = "viewspec_tests.rs"]
mod tests;
