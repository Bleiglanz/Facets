//! The row query builder: everything about reading and writing the rows of a row source
//! that can be decided without the database.
//!
//! Queries against `row_<n>` tables are built at run time. Identifiers come only from the
//! catalog passed in (`facet_def.pg_table`, `column_def.pg_name`), are checked against
//! `^[a-z_][a-z0-9_]*$` and double-quoted; requests name columns by `column_def.id`. Values
//! are always bound. `model::tables` loads the catalog and runs what is built here.

use crate::db::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use uuid::Uuid;

/// Quotes a catalog identifier after validating it.
pub fn ident(name: &str) -> AppResult<String> {
    let mut chars = name.chars();
    let ok = matches!(chars.next(), Some('a'..='z' | '_'))
        && chars.all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_'))
        && name.len() <= 63;
    if !ok {
        return Err(AppError::internal("invalid identifier in catalog"));
    }
    Ok(format!("\"{name}\""))
}

pub const KINDS: [&str; 8] = [
    "text",
    "integer",
    "numeric",
    "boolean",
    "date",
    "timestamp",
    "richtext",
    "relation",
];

#[derive(Clone, Debug, Serialize)]
pub struct Column {
    pub id: i32,
    pub name: String,
    #[serde(skip)]
    pub pg_name: String,
    pub kind: String,
    /// For relations: the target table (datatable object id).
    pub target: Option<Uuid>,
    pub target_name: Option<String>,
    #[serde(skip)]
    pub target_facet: Option<i32>,
    /// For relations, from the catalog: the table of the target facet and its primary
    /// (first text) column, which gives a target row its title.
    #[serde(skip)]
    pub target_table: Option<String>,
    #[serde(skip)]
    pub target_primary: Option<String>,
    /// A "File" column: a relation to the `file` facet, holding a file attached to the row.
    pub file: bool,
    /// A relation to people (the assignee of a ticket): users are offered, not groups.
    pub people: bool,
    /// The values a text column is limited to (the priority of a ticket), else empty.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<String>,
    pub primary: bool,
}

/// The priorities of a ticket, as the table's check constraint lists them.
pub const PRIORITIES: [&str; 4] = ["low", "normal", "high", "urgent"];

#[derive(Clone, Debug)]
pub struct Table {
    pub id: Uuid,
    pub name: String,
    pub container_id: Option<Uuid>,
    pub facet_id: i32,
    pub pg_table: String,
    pub rights: i32,
    pub columns: Vec<Column>,
    /// For the tickets of a space: the space. The facet table is shared by all spaces, so
    /// every query is limited to the rows contained in it.
    pub scope: Option<Uuid>,
}

impl Table {
    /// The tickets of a space, not the rows of a user table.
    pub fn is_tickets(&self) -> bool {
        self.scope.is_some()
    }

    pub fn primary(&self) -> Option<&Column> {
        self.columns.iter().find(|c| c.primary)
    }

    pub fn column(&self, id: i32) -> AppResult<&Column> {
        self.columns
            .iter()
            .find(|c| c.id == id)
            .ok_or_else(|| AppError::BadRequest(format!("unknown column {id}")))
    }

    pub fn can_write(&self) -> bool {
        crate::model::policy::controls(self.rights).edit
    }

    pub fn can_admin(&self) -> bool {
        crate::model::policy::controls(self.rights).schema
    }
}

/// What a filter, a sort or a grouping refers to: a column of the catalog, or one of the
/// pseudo-columns every object has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Key {
    Col(i32),
    State,
    CreatedAt,
    CreatedBy,
}

impl Key {
    /// From JSON: a column id, or "state", "created_at", "created_by".
    pub fn from_json(v: &Value) -> Option<Key> {
        match v {
            Value::Number(n) => n.as_i64().and_then(|n| i32::try_from(n).ok()).map(Key::Col),
            Value::String(s) => match s.as_str() {
                "state" => Some(Key::State),
                "created_at" => Some(Key::CreatedAt),
                "created_by" => Some(Key::CreatedBy),
                other => other.parse().ok().map(Key::Col),
            },
            _ => None,
        }
    }

    pub fn to_json(self) -> Value {
        match self {
            Key::Col(id) => json!(id),
            Key::State => json!("state"),
            Key::CreatedAt => json!("created_at"),
            Key::CreatedBy => json!("created_by"),
        }
    }

    /// The kind whose operators and values apply.
    pub fn kind(self, table: &Table) -> AppResult<&str> {
        Ok(match self {
            Key::Col(id) => table.column(id)?.kind.as_str(),
            Key::State => "state",
            Key::CreatedAt => "timestamp",
            Key::CreatedBy => "relation",
        })
    }
}

impl<'de> Deserialize<'de> for Key {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        let v = Value::deserialize(d)?;
        Key::from_json(&v).ok_or_else(|| serde::de::Error::custom("unknown column"))
    }
}

/// The filter operators a kind has.
pub fn ops_of(kind: &str) -> &'static [&'static str] {
    match kind {
        "text" => &["contains", "equals", "empty"],
        "richtext" => &["contains", "equals", "empty"],
        "integer" | "numeric" | "date" => &["=", "<", ">", "between"],
        "timestamp" => &["=", "<", ">", "between"],
        "boolean" => &["is"],
        "relation" => &["is"],
        "state" => &["is", "is_not"],
        _ => &[],
    }
}

#[derive(Deserialize, Debug, Clone)]
pub struct Filter {
    #[serde(alias = "column")]
    pub col: Key,
    pub op: String,
    #[serde(default)]
    pub value: Option<Value>,
    #[serde(default)]
    pub value2: Option<Value>,
    /// What a relation filter shows for its value (the target's title when it was chosen).
    #[serde(default)]
    pub label: Option<String>,
}

#[derive(Debug, Default, Clone)]
pub struct RowQuery {
    pub page: i64,
    pub size: i64,
    /// (key, ascending), in order of precedence.
    pub sorts: Vec<(Key, bool)>,
    pub filters: Vec<Filter>,
    pub q: Option<String>,
    /// More than a grid page at once (boards and calendars): the most rows to return.
    pub cap: Option<i64>,
    /// Also say, per row, which states the caller may move it to.
    pub moves: bool,
}

/// SQL building with bound parameters.
#[derive(Debug, Default)]
pub(crate) struct Sql {
    pub(crate) text: String,
    pub(crate) params: Vec<Option<String>>,
}

impl Sql {
    pub(crate) fn bind(&mut self, v: Option<String>) -> String {
        self.params.push(v);
        format!("${}", self.params.len())
    }
}

pub(crate) fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// The SQL type a kind's values are cast to.
pub(crate) fn cast(kind: &str) -> &'static str {
    match kind {
        "integer" => "bigint",
        "numeric" => "numeric",
        "boolean" => "boolean",
        "date" => "date",
        "timestamp" => "timestamptz",
        "relation" => "uuid",
        _ => "text",
    }
}

/// A JSON value as the text form that PostgreSQL casts to the column type.
pub(crate) fn value_text(kind: &str, v: &Value) -> AppResult<Option<String>> {
    let bad = || AppError::BadRequest(format!("invalid value for a {kind} column"));
    Ok(match (kind, v) {
        (_, Value::Null) => None,
        ("text" | "richtext", Value::String(s)) => Some(s.clone()),
        ("text", Value::Number(n)) => Some(n.to_string()),
        ("integer", Value::Number(n)) if n.is_i64() => Some(n.to_string()),
        ("integer", Value::Number(n)) => {
            let f = n.as_f64().ok_or_else(bad)?;
            if f.fract() != 0.0 {
                return Err(AppError::BadRequest("whole numbers only".into()));
            }
            Some((f as i64).to_string())
        }
        ("integer", Value::String(s)) => {
            let s = s.trim();
            if s.is_empty() {
                None
            } else {
                Some(
                    s.parse::<i64>()
                        .map_err(|_| AppError::BadRequest("whole numbers only".into()))?
                        .to_string(),
                )
            }
        }
        ("numeric", Value::Number(n)) => Some(n.to_string()),
        ("numeric", Value::String(s)) => {
            let s = s.trim();
            if s.is_empty() {
                None
            } else {
                s.parse::<f64>()
                    .map_err(|_| AppError::BadRequest("not a number".into()))?;
                Some(s.to_string())
            }
        }
        ("boolean", Value::Bool(b)) => Some(b.to_string()),
        ("date" | "timestamp", Value::String(s)) => {
            let s = s.trim();
            if s.is_empty() {
                None
            } else {
                Some(s.to_string())
            }
        }
        ("relation", Value::String(s)) => {
            let s = s.trim();
            if s.is_empty() {
                None
            } else {
                Some(s.parse::<Uuid>().map_err(|_| bad())?.to_string())
            }
        }
        _ => return Err(bad()),
    })
}

/// Builds a jsonb object of the cells, keyed by column id.
fn cells_expr(table: &Table, alias: &str) -> AppResult<String> {
    if table.columns.is_empty() {
        return Ok("'{}'::jsonb".into());
    }
    let mut parts = Vec::new();
    for chunk in table.columns.chunks(40) {
        let mut args = Vec::new();
        for c in chunk {
            let col = format!("{alias}.{}", ident(&c.pg_name)?);
            args.push(format!("'{}', {col}", c.id));
        }
        parts.push(format!("jsonb_build_object({})", args.join(", ")));
    }
    Ok(parts.join(" || "))
}

/// Relation titles: for each relation column, the target row's primary title, whether the
/// target is readable at all.
pub(crate) fn relation_exprs(table: &Table, alias: &str) -> AppResult<String> {
    let mut args = Vec::new();
    for c in table.columns.iter().filter(|c| c.kind == "relation") {
        let Some(tt) = &c.target_table else { continue };
        let col = format!("{alias}.{}", ident(&c.pg_name)?);
        let title = match &c.target_primary {
            Some(p) => format!("t.{}", ident(p)?),
            None => "''".into(),
        };
        args.push(format!(
            "'{id}', case when {col} is null then null else jsonb_build_object(
                'id', {col},
                'title', (select {title} from {tt} t join object ot on ot.id = t.object_id
                          where t.object_id = {col} and ot.deleted_at is null),
                'access', exists (select 1 from object ot where ot.id = {col} and ot.deleted_at is null){image}) end",
            id = c.id,
            tt = ident(tt)?,
            image = if c.file {
                format!(
                    ", 'image', coalesce((select fi.media_type in ('image/png', 'image/jpeg', 'image/gif', 'image/webp')
                        from file fi where fi.object_id = {col}), false)"
                )
            } else {
                String::new()
            },
        ));
    }
    if args.is_empty() {
        return Ok("'{}'::jsonb".into());
    }
    Ok(format!("jsonb_build_object({})", args.join(", ")))
}

/// The SQL expression of a key, on the row `r` and its object `o` (state: `ws`).
fn key_expr(table: &Table, key: Key) -> AppResult<String> {
    Ok(match key {
        Key::Col(id) => format!("r.{}", ident(&table.column(id)?.pg_name)?),
        Key::State => "ws.name".into(),
        Key::CreatedAt => "o.created_at".into(),
        Key::CreatedBy => "o.created_by".into(),
    })
}

fn where_clause(table: &Table, q: &RowQuery, sql: &mut Sql) -> AppResult<String> {
    let mut conds = vec!["o.deleted_at is null".to_string()];
    if let Some(scope) = table.scope {
        let p = sql.bind(Some(scope.to_string()));
        conds.push(format!("o.container_id = {p}::uuid"));
    }
    for f in &q.filters {
        let kind = f.col.kind(table)?.to_string();
        let col = key_expr(table, f.col)?;
        let ty = cast(&kind);
        let val = |v: &Option<Value>| -> AppResult<Option<String>> {
            match v {
                Some(v) => value_text(if kind == "state" { "text" } else { &kind }, v),
                None => Ok(None),
            }
        };
        let cond = match (kind.as_str(), f.op.as_str()) {
            ("state", "is") => {
                let p = sql.bind(val(&f.value)?);
                format!("ws.name = {p}")
            }
            ("state", "is_not") => {
                let p = sql.bind(val(&f.value)?);
                format!("ws.name is distinct from {p}")
            }
            ("text" | "richtext", "contains") => {
                let v = val(&f.value)?.unwrap_or_default();
                let p = sql.bind(Some(format!("%{}%", like_escape(&v))));
                format!("{col} ilike {p}")
            }
            ("text" | "richtext", "equals") => {
                let p = sql.bind(val(&f.value)?);
                format!("{col} = {p}")
            }
            ("text" | "richtext", "empty") => format!("coalesce({col}, '') = ''"),
            ("integer" | "numeric" | "date" | "timestamp", op @ ("=" | "<" | ">")) => {
                let p = sql.bind(val(&f.value)?);
                format!("{col} {op} {p}::{ty}")
            }
            ("integer" | "numeric" | "date" | "timestamp", "between") => {
                let a = sql.bind(val(&f.value)?);
                let b = sql.bind(val(&f.value2)?);
                format!("{col} between {a}::{ty} and {b}::{ty}")
            }
            ("boolean", "is") => {
                let p = sql.bind(val(&f.value)?);
                format!("coalesce({col}, false) = {p}::boolean")
            }
            ("relation", "is") => match val(&f.value)? {
                Some(v) => {
                    let p = sql.bind(Some(v));
                    format!("{col} = {p}::uuid")
                }
                None => format!("{col} is null"),
            },
            (kind, op) => {
                return Err(AppError::BadRequest(format!(
                    "filter {op} is not available for {kind} columns"
                )));
            }
        };
        conds.push(cond);
    }
    if let Some(text) = q.q.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
        let p = sql.bind(Some(format!("%{}%", like_escape(text))));
        let mut ors = Vec::new();
        for c in table
            .columns
            .iter()
            .filter(|c| c.kind == "text" || c.kind == "richtext")
        {
            ors.push(format!("r.{} ilike {p}", ident(&c.pg_name)?));
        }
        if ors.is_empty() {
            conds.push("false".into());
        } else {
            conds.push(format!("({})", ors.join(" or ")));
        }
    }
    Ok(conds.join(" and "))
}

/// The filter of a query as SQL over `r`, `o` and `ws`, with its bound values in order.
pub(crate) fn where_sql(table: &Table, q: &RowQuery) -> AppResult<(String, Vec<Option<String>>)> {
    let mut sql = Sql::default();
    let wh = where_clause(table, q, &mut sql)?;
    Ok((wh, sql.params))
}

#[derive(Serialize, Debug)]
pub struct RowData {
    pub id: Uuid,
    pub cells: Value,
    pub relations: Value,
    /// What is not a column: the workflow state, and the number of a ticket.
    pub meta: Value,
}

/// The `meta` of a row: `{state, category, number}`.
fn meta_expr(table: &Table) -> &'static str {
    if table.is_tickets() {
        "jsonb_build_object('state', ws.name, 'category', ws.category, 'number', r.number)"
    } else {
        "jsonb_build_object('state', ws.name, 'category', ws.category)"
    }
}

/// `{to: [state names]}`: the transitions the caller may make from the row's state.
const MOVES: &str = "jsonb_build_object('to', coalesce((
    select jsonb_agg(s2.name order by s2.position, s2.id)
    from workflow_transition t
    join workflow_state s2 on s2.workflow_id = t.workflow_id and s2.id = t.to_state
    where t.workflow_id = o.workflow_id and t.from_state = o.state_id
      and my_rights(o.id) & t.required_right <> 0), '[]'::jsonb))";

pub(crate) const STATE_JOIN: &str =
    "left join workflow_state ws on ws.workflow_id = o.workflow_id and ws.id = o.state_id";

/// The title of a row: its primary column's value.
pub fn row_title(table: &Table, row: &RowData) -> String {
    table
        .primary()
        .and_then(|p| row.cells.get(p.id.to_string()))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The text form of a value for a column, with the column's own limits applied.
fn checked_text(c: &Column, v: &Value) -> AppResult<Option<String>> {
    let text = value_text(&c.kind, v)?;
    if !c.choices.is_empty() {
        match &text {
            Some(t) if c.choices.contains(t) => {}
            _ => {
                return Err(AppError::Rule(format!(
                    "{} is one of: {}",
                    c.name,
                    c.choices.join(", ")
                )));
            }
        }
    }
    Ok(text)
}

/// The `order by` list of a query: its sorts in order, then creation time and id, so that
/// pages are stable.
pub(crate) fn order_by(table: &Table, sorts: &[(Key, bool)]) -> AppResult<String> {
    let mut order = Vec::new();
    for (key, asc) in sorts {
        let dir = if *asc { "asc" } else { "desc" };
        let expr = match key {
            Key::State => "ws.position".to_string(),
            Key::CreatedAt => "o.created_at".to_string(),
            Key::CreatedBy => {
                "(select p.name from principal p where p.object_id = o.created_by)".to_string()
            }
            Key::Col(col) => {
                let c = table.column(*col)?;
                let plain = format!("r.{}", ident(&c.pg_name)?);
                if c.kind == "relation" {
                    // Sort relations by the target's title.
                    match (&c.target_table, &c.target_primary) {
                        (Some(tt), Some(p)) => format!(
                            "(select t.{} from {} t where t.object_id = {plain})",
                            ident(p)?,
                            ident(tt)?,
                        ),
                        _ => plain,
                    }
                } else if c.kind == "text" || c.kind == "richtext" {
                    format!("lower({plain})")
                } else {
                    plain
                }
            }
        };
        order.push(format!("{expr} {dir} nulls last"));
    }
    order.push("o.created_at".into());
    order.push("o.id".into());
    Ok(order.join(", "))
}

/// The page of a query once the number of matching rows is known.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Paging {
    pub size: i64,
    pub page: i64,
    pub offset: i64,
    pub last_page: i64,
}

/// A grid page holds at most 200 rows; boards and calendars ask for more through `cap`,
/// which never exceeds 2000. A page before the first is the first.
pub fn paging(q: &RowQuery, total: i64) -> Paging {
    let size = q.size.clamp(1, q.cap.unwrap_or(200).clamp(1, 2000));
    let page = q.page.max(1);
    Paging {
        size,
        page,
        offset: (page - 1).saturating_mul(size),
        last_page: ((total.max(0) + size - 1) / size).max(1),
    }
}

/// Counts the rows a query matches.
pub(crate) fn count_sql(table: &Table, q: &RowQuery) -> AppResult<Sql> {
    let t = ident(&table.pg_table)?;
    let mut sql = Sql::default();
    let wh = where_clause(table, q, &mut sql)?;
    sql.text = format!(
        "select count(*) from {t} r join object o on o.id = r.object_id {STATE_JOIN} where {wh}"
    );
    Ok(sql)
}

/// One page of the rows a query matches, with cells, relation titles and meta.
pub(crate) fn rows_sql(table: &Table, q: &RowQuery, p: Paging) -> AppResult<Sql> {
    let t = ident(&table.pg_table)?;
    let mut sql = Sql::default();
    let wh = where_clause(table, q, &mut sql)?;
    let order = order_by(table, &q.sorts)?;
    let limit = sql.bind(Some(p.size.to_string()));
    let offset = sql.bind(Some(p.offset.to_string()));
    sql.text = format!(
        "select r.object_id as id, {cells} as cells, {rels} as relations, {meta} as meta
         from {t} r join object o on o.id = r.object_id {STATE_JOIN}
         where {wh}
         order by {order}
         limit {limit}::bigint offset {offset}::bigint",
        meta = if q.moves {
            format!("{} || {MOVES}", meta_expr(table))
        } else {
            meta_expr(table).to_string()
        },
        cells = cells_expr(table, "r")?,
        rels = relation_exprs(table, "r")?,
    );
    Ok(sql)
}

/// One live row by id (and, for tickets, of the table's space).
pub(crate) fn row_sql(table: &Table, id: Uuid) -> AppResult<Sql> {
    let t = ident(&table.pg_table)?;
    let mut sql = Sql::default();
    let p = sql.bind(Some(id.to_string()));
    let scoped = match table.scope {
        Some(scope) => {
            let p = sql.bind(Some(scope.to_string()));
            format!(" and o.container_id = {p}::uuid")
        }
        None => String::new(),
    };
    sql.text = format!(
        "select r.object_id as id, {cells} as cells, {rels} as relations, {meta} as meta
         from {t} r join object o on o.id = r.object_id {STATE_JOIN}
         where r.object_id = {p}::uuid and o.deleted_at is null{scoped}",
        meta = meta_expr(table),
        cells = cells_expr(table, "r")?,
        rels = relation_exprs(table, "r")?,
    );
    Ok(sql)
}

/// A column id as requests name it in the keys of a JSON object.
fn column_of<'a>(table: &'a Table, key: &str) -> AppResult<&'a Column> {
    let id: i32 = key
        .parse()
        .map_err(|_| AppError::BadRequest(format!("unknown column {key}")))?;
    table.column(id)
}

/// An update of cells, ready to run, and the relation values the database still has to
/// check (the target must be a live, readable row of the right kind).
#[derive(Debug)]
pub(crate) struct CellUpdate {
    pub(crate) sql: Sql,
    pub(crate) relations: Vec<(i32, Option<String>)>,
}

/// Builds the update for `{ "<column id>": value }`. Values are converted by the column's
/// kind; an empty string becomes null. Rich text is refused: it changes only in its editor.
pub(crate) fn update_sql(
    table: &Table,
    row: Uuid,
    values: &Map<String, Value>,
) -> AppResult<CellUpdate> {
    let mut sql = Sql::default();
    let mut sets = Vec::new();
    let mut relations = Vec::new();
    for (key, v) in values {
        let c = column_of(table, key)?;
        if c.kind == "richtext" {
            return Err(AppError::BadRequest(
                "rich text is edited in its editor".into(),
            ));
        }
        let text = checked_text(c, v)?;
        if c.kind == "relation" {
            relations.push((c.id, text.clone()));
        }
        let p = sql.bind(text);
        sets.push(format!("{} = {p}::{}", ident(&c.pg_name)?, cast(&c.kind)));
    }
    let p = sql.bind(Some(row.to_string()));
    sql.text = format!(
        "update {} set {} where object_id = {p}::uuid",
        ident(&table.pg_table)?,
        sets.join(", ")
    );
    Ok(CellUpdate { sql, relations })
}

/// The values of a new row as `row_create` takes them, keyed by display name, without the
/// nulls, and the relation values still to be checked.
pub(crate) type NewRow = (Map<String, Value>, Vec<(i32, Option<String>)>);

pub(crate) fn new_row_values(table: &Table, values: &Map<String, Value>) -> AppResult<NewRow> {
    let mut by_name = Map::new();
    let mut relations = Vec::new();
    for (key, v) in values {
        let c = column_of(table, key)?;
        let text = value_text(&c.kind, v)?;
        if c.kind == "relation" {
            relations.push((c.id, text));
        }
        if !v.is_null() {
            by_name.insert(c.name.clone(), v.clone());
        }
    }
    Ok((by_name, relations))
}

/// The filters of a grid request: a JSON array of `{col, op, value, value2}`.
pub fn parse_filters(raw: Option<&str>) -> AppResult<Vec<Filter>> {
    match raw.filter(|f| !f.trim().is_empty()) {
        Some(f) => serde_json::from_str(f)
            .map_err(|e| AppError::BadRequest(format!("invalid filters: {e}"))),
        None => Ok(Vec::new()),
    }
}

#[derive(Deserialize)]
struct SortParam {
    column: Key,
    #[serde(default)]
    dir: Option<String>,
}

/// The sorts of a grid request: a JSON array of `{column, dir}` (eight at most), or else
/// the single `sort` and `dir`. Anything but "desc" is ascending.
pub fn parse_sorts(
    raw: Option<&str>,
    sort: Option<Key>,
    dir: Option<&str>,
) -> AppResult<Vec<(Key, bool)>> {
    match raw.filter(|f| !f.trim().is_empty()) {
        Some(f) => Ok(serde_json::from_str::<Vec<SortParam>>(f)
            .map_err(|e| AppError::BadRequest(format!("invalid sorts: {e}")))?
            .into_iter()
            .take(8)
            .map(|s| (s.column, s.dir.as_deref() != Some("desc")))
            .collect()),
        None => Ok(sort.map(|c| (c, dir != Some("desc"))).into_iter().collect()),
    }
}

/// The name of a new or renamed column.
pub fn clean_column_name(name: &str) -> AppResult<&str> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::Rule("The column needs a name".into()));
    }
    if name.chars().count() > 100 {
        return Err(AppError::Rule("The column name is too long".into()));
    }
    Ok(name)
}

/// A catalog for unit tests: one column of every kind.
#[cfg(test)]
#[path = "rowsql_fixtures.rs"]
pub(crate) mod fixtures;

#[cfg(test)]
#[path = "rowsql_tests.rs"]
mod tests;
