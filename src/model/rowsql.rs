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

pub const KINDS: [&str; 10] = [
    "text",
    "integer",
    "numeric",
    "boolean",
    "date",
    "timestamp",
    "richtext",
    "choice",
    "relation",
    "file",
];

/// The colours an option of a choice column can have (tokens of the style sheet).
pub const CHOICE_COLORS: [&str; 8] = [
    "gray", "blue", "green", "amber", "red", "purple", "pink", "teal",
];

/// One option of a choice column. A cell stores the id.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct Choice {
    pub id: i32,
    pub label: String,
    pub color: String,
}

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
    /// Relation and file columns: the cell holds any number of targets, not one at most.
    pub multi: bool,
    /// A "File" column (kind `file`): the files attached to the row that the cell lists.
    pub file: bool,
    /// A relation to people (the assignee of a ticket): users are offered, not groups.
    pub people: bool,
    /// The options of a choice column, in their order.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub choices: Vec<Choice>,
    /// The column with the role `title`: its value is the row's title.
    pub primary: bool,
}

impl Column {
    /// Relation and file columns have no physical column: their values are rows in `edge`,
    /// written by `relation_set`.
    pub fn is_list(&self) -> bool {
        self.kind == "relation" || self.kind == "file"
    }

    /// The rows of `edge` that are this column's values on the row `r`.
    fn edges(&self) -> String {
        format!(
            "from edge e where e.src = r.object_id and e.src_column = {} and e.kind = 'relation'",
            self.id
        )
    }
}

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
    /// The tags an object carries (edges of kind 'tag'): filtered by, never sorted or
    /// grouped by.
    Tags,
}

impl Key {
    /// From JSON: a column id, or "state", "created_at", "created_by", "tags".
    pub fn from_json(v: &Value) -> Option<Key> {
        match v {
            Value::Number(n) => n.as_i64().and_then(|n| i32::try_from(n).ok()).map(Key::Col),
            Value::String(s) => match s.as_str() {
                "state" => Some(Key::State),
                "created_at" => Some(Key::CreatedAt),
                "created_by" => Some(Key::CreatedBy),
                "tags" => Some(Key::Tags),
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
            Key::Tags => json!("tags"),
        }
    }

    /// The kind whose operators and values apply.
    pub fn kind(self, table: &Table) -> AppResult<&str> {
        Ok(match self {
            Key::Col(id) => table.column(id)?.kind.as_str(),
            Key::State => "state",
            Key::CreatedAt => "timestamp",
            Key::CreatedBy => "person",
            Key::Tags => "tags",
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
        "choice" => &["is", "is_not", "is_empty"],
        "relation" | "file" => &["contains_any", "contains_all", "is_empty"],
        "person" => &["is"],
        "tags" => &["has_any", "has_all", "has_none"],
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
    /// After the sorts, the manual order of the rows (boards) instead of their age.
    pub manual: bool,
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
        "choice" => "int",
        "person" => "uuid",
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
        ("person", Value::String(s)) => {
            let s = s.trim();
            if s.is_empty() {
                None
            } else {
                Some(s.parse::<Uuid>().map_err(|_| bad())?.to_string())
            }
        }
        ("choice", Value::Number(n)) => Some(
            n.as_i64()
                .and_then(|n| i32::try_from(n).ok())
                .ok_or_else(bad)?
                .to_string(),
        ),
        ("choice", Value::String(s)) => {
            let s = s.trim();
            if s.is_empty() {
                None
            } else {
                Some(s.parse::<i32>().map_err(|_| bad())?.to_string())
            }
        }
        // A list of targets, as PostgreSQL reads a uuid[]: never null, at least "{}".
        ("relation" | "file" | "tags", v) => Some(uuid_array(&id_list(v)?)),
        _ => return Err(bad()),
    })
}

/// The most targets one relation or file cell (or one filter) takes.
pub const MAX_TARGETS: usize = 200;

/// The targets of a relation or file cell as requests give them: a list of ids, one id, or
/// nothing. Without duplicates, in the order given.
pub(crate) fn id_list(v: &Value) -> AppResult<Vec<Uuid>> {
    let bad = || AppError::BadRequest("invalid value for a relation column".into());
    let one = |v: &Value| -> AppResult<Option<Uuid>> {
        match v {
            Value::String(s) if s.trim().is_empty() => Ok(None),
            Value::String(s) => Ok(Some(s.trim().parse::<Uuid>().map_err(|_| bad())?)),
            _ => Err(bad()),
        }
    };
    let mut ids = Vec::new();
    match v {
        Value::Null => {}
        Value::Array(a) => {
            if a.len() > MAX_TARGETS {
                return Err(AppError::Rule(format!(
                    "A cell holds {MAX_TARGETS} links at most"
                )));
            }
            for x in a {
                if let Some(id) = one(x)?
                    && !ids.contains(&id)
                {
                    ids.push(id);
                }
            }
        }
        other => ids.extend(one(other)?),
    }
    Ok(ids)
}

/// Ids as the text PostgreSQL casts to `uuid[]`.
pub(crate) fn uuid_array(ids: &[Uuid]) -> String {
    let parts: Vec<String> = ids.iter().map(Uuid::to_string).collect();
    format!("{{{}}}", parts.join(","))
}

/// Builds a jsonb object of the cells, keyed by column id.
fn cells_expr(table: &Table, alias: &str) -> AppResult<String> {
    // Relation and file columns have no physical column; `relation_exprs` reads them.
    let scalar: Vec<&Column> = table.columns.iter().filter(|c| !c.is_list()).collect();
    if scalar.is_empty() {
        return Ok("'{}'::jsonb".into());
    }
    let mut parts = Vec::new();
    for chunk in scalar.chunks(40) {
        let mut args = Vec::new();
        for c in chunk {
            let col = format!("{alias}.{}", ident(&c.pg_name)?);
            args.push(format!("'{}', {col}", c.id));
        }
        parts.push(format!("jsonb_build_object({})", args.join(", ")));
    }
    Ok(parts.join(" || "))
}

/// The targets of every relation and file column, keyed by column id: a list, in the cell's
/// order, of `{id, title, access}`. A target the caller cannot read, or a deleted one, has
/// no title and `access` false. Files also say whether they are images.
pub(crate) fn relation_exprs(table: &Table, alias: &str) -> AppResult<String> {
    let mut args = Vec::new();
    for c in table.columns.iter().filter(|c| c.is_list()) {
        let image = if c.file {
            ", 'image', coalesce((select fi.media_type in ('image/png', 'image/jpeg', 'image/gif', 'image/webp')
                        from file fi where fi.object_id = e.dst), false)"
        } else {
            ""
        };
        args.push(format!(
            "'{id}', coalesce((select jsonb_agg(jsonb_build_object(
                'id', e.dst, 'title', ot.title, 'access', ot.id is not null{image}) order by e.position)
                from edge e left join object ot on ot.id = e.dst and ot.deleted_at is null
                where e.src = {alias}.object_id and e.src_column = {id} and e.kind = 'relation'), '[]'::jsonb)",
            id = c.id,
        ));
    }
    if args.is_empty() {
        return Ok("'{}'::jsonb".into());
    }
    let mut parts = Vec::new();
    for chunk in args.chunks(40) {
        parts.push(format!("jsonb_build_object({})", chunk.join(", ")));
    }
    Ok(parts.join(" || "))
}

/// The SQL expression of a key, on the row `r` and its object `o` (state: `ws`).
fn key_expr(table: &Table, key: Key) -> AppResult<String> {
    Ok(match key {
        Key::Col(id) => {
            let c = table.column(id)?;
            if c.is_list() {
                // The first target: what a single-valued relation groups by.
                format!("(select e.dst {} order by e.position limit 1)", c.edges())
            } else {
                format!("r.{}", ident(&c.pg_name)?)
            }
        }
        Key::State => "ws.name".into(),
        Key::CreatedAt => "o.created_at".into(),
        Key::CreatedBy => "o.created_by".into(),
        Key::Tags => {
            return Err(AppError::BadRequest(
                "tags can be filtered by, not sorted or grouped by".into(),
            ));
        }
    })
}

/// The tags of the object `{obj}` (an SQL expression of the caller's own writing, never
/// input) that the caller can read, as `[{id, name, color}]` in their order. The row level
/// security of `tag` leaves out the ones of spaces the caller does not read; `live` leaves
/// out the ones in the trash.
pub(crate) fn tags_expr(obj: &'static str) -> String {
    format!(
        "coalesce((
    select jsonb_agg(jsonb_build_object('id', tg.object_id, 'name', tg.name, 'color', tg.color)
                     order by te.position, tg.object_id)
    from edge te join tag tg on tg.object_id = te.dst
    where te.src = {obj} and te.kind = 'tag' and tg.live), '[]'::jsonb)"
    )
}

/// The live tags among `$p` that the row `r` carries.
const TAGS_OF_ROW: &str = "from edge te join tag tg on tg.object_id = te.dst
    where te.src = r.object_id and te.kind = 'tag' and tg.live";

fn where_clause(table: &Table, q: &RowQuery, sql: &mut Sql) -> AppResult<String> {
    let mut conds = vec!["o.deleted_at is null".to_string()];
    if let Some(scope) = table.scope {
        let p = sql.bind(Some(scope.to_string()));
        conds.push(format!("o.container_id = {p}::uuid"));
    }
    for f in &q.filters {
        let kind = f.col.kind(table)?.to_string();
        if f.col == Key::Tags {
            let p = sql.bind(
                match &f.value {
                    Some(v) => value_text("tags", v)?,
                    None => None,
                }
                .or_else(|| Some("{}".into())),
            );
            let hit = format!("{TAGS_OF_ROW} and te.dst = any ({p}::uuid[])");
            conds.push(match f.op.as_str() {
                "has_any" => format!("exists (select 1 {hit})"),
                "has_none" => format!("not exists (select 1 {hit})"),
                "has_all" => format!("(select count(*) {hit}) = cardinality({p}::uuid[])"),
                op => {
                    return Err(AppError::BadRequest(format!(
                        "filter {op} is not available for tags"
                    )));
                }
            });
            continue;
        }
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
            ("person", "is") => match val(&f.value)? {
                Some(v) => {
                    let p = sql.bind(Some(v));
                    format!("{col} = {p}::uuid")
                }
                None => format!("{col} is null"),
            },
            ("choice", "is") => match val(&f.value)? {
                Some(v) => {
                    let p = sql.bind(Some(v));
                    format!("{col} = {p}::int")
                }
                None => format!("{col} is null"),
            },
            ("choice", "is_not") => {
                let p = sql.bind(val(&f.value)?);
                format!("{col} is distinct from {p}::int")
            }
            ("choice", "is_empty") => format!("{col} is null"),
            ("relation" | "file", op) => {
                let Key::Col(id) = f.col else {
                    return Err(AppError::BadRequest("not a relation column".into()));
                };
                let edges = table.column(id)?.edges();
                match op {
                    "is_empty" => format!("not exists (select 1 {edges})"),
                    "contains_any" => {
                        let p = sql.bind(val(&f.value)?.or_else(|| Some("{}".into())));
                        format!("exists (select 1 {edges} and e.dst = any ({p}::uuid[]))")
                    }
                    "contains_all" => {
                        let p = sql.bind(val(&f.value)?.or_else(|| Some("{}".into())));
                        format!(
                            "(select count(*) {edges} and e.dst = any ({p}::uuid[])) = cardinality({p}::uuid[])"
                        )
                    }
                    op => {
                        return Err(AppError::BadRequest(format!(
                            "filter {op} is not available for {kind} columns"
                        )));
                    }
                }
            }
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
    /// The tags the caller can read: `[{id, name, color}]`.
    pub tags: Value,
    /// What is not a column: the workflow state, and the number of a ticket.
    pub meta: Value,
}

/// The `meta` of a row: `{state, category, position, number}`.
fn meta_expr(table: &Table) -> &'static str {
    if table.is_tickets() {
        "jsonb_build_object('state', ws.name, 'category', ws.category, 'position', o.position, 'number', r.number)"
    } else {
        "jsonb_build_object('state', ws.name, 'category', ws.category, 'position', o.position)"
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

/// The title of a row: its title column's value.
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
    if c.kind == "choice"
        && let Some(t) = &text
        && !c.choices.iter().any(|ch| ch.id.to_string() == *t)
    {
        let labels: Vec<&str> = c.choices.iter().map(|ch| ch.label.as_str()).collect();
        return Err(AppError::Rule(format!(
            "{} is one of: {}",
            c.name,
            labels.join(", ")
        )));
    }
    Ok(text)
}

/// The targets a request gives for a relation or file column, within the column's limit.
fn checked_targets(c: &Column, v: &Value) -> AppResult<Vec<Uuid>> {
    let ids = id_list(v)?;
    if !c.multi && ids.len() > 1 {
        return Err(AppError::Rule(format!("{} holds one link", c.name)));
    }
    Ok(ids)
}

/// The `order by` list of a query: its sorts in order, then creation time and id, so that
/// pages are stable.
pub(crate) fn order_by(table: &Table, sorts: &[(Key, bool)], manual: bool) -> AppResult<String> {
    let mut order = Vec::new();
    for (key, asc) in sorts {
        let dir = if *asc { "asc" } else { "desc" };
        let expr = match key {
            Key::State => "ws.position".to_string(),
            Key::CreatedAt => "o.created_at".to_string(),
            Key::CreatedBy => {
                "(select p.name from principal p where p.object_id = o.created_by)".to_string()
            }
            Key::Tags => key_expr(table, Key::Tags)?,
            Key::Col(col) => {
                let c = table.column(*col)?;
                if c.is_list() {
                    // By the title of the first target the caller can read.
                    format!(
                        "(select lower(ot.title) from edge e join object ot on ot.id = e.dst
                          where e.src = r.object_id and e.src_column = {} and e.kind = 'relation'
                            and ot.deleted_at is null
                          order by e.position limit 1)",
                        c.id
                    )
                } else {
                    let plain = format!("r.{}", ident(&c.pg_name)?);
                    match c.kind.as_str() {
                        // In the order of the options, not of their ids or labels.
                        "choice" => format!(
                            "(select ch.position from column_choice ch where ch.id = {plain})"
                        ),
                        "text" | "richtext" => format!("lower({plain})"),
                        _ => plain,
                    }
                }
            }
        };
        order.push(format!("{expr} {dir} nulls last"));
    }
    order.push(if manual { "o.position" } else { "o.created_at" }.into());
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
    let order = order_by(table, &q.sorts, q.manual)?;
    let limit = sql.bind(Some(p.size.to_string()));
    let offset = sql.bind(Some(p.offset.to_string()));
    sql.text = format!(
        "select r.object_id as id, {cells} as cells, {rels} as relations, {tags} as tags, {meta} as meta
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
        tags = tags_expr("r.object_id"),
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
        "select r.object_id as id, {cells} as cells, {rels} as relations, {tags} as tags, {meta} as meta
         from {t} r join object o on o.id = r.object_id {STATE_JOIN}
         where r.object_id = {p}::uuid and o.deleted_at is null{scoped}",
        meta = meta_expr(table),
        cells = cells_expr(table, "r")?,
        rels = relation_exprs(table, "r")?,
        tags = tags_expr("r.object_id"),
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

/// An update of cells: the statement for the columns the table holds itself (none when
/// only relations change), and the new targets of each relation or file column, which
/// `relation_set` writes.
#[derive(Debug)]
pub(crate) struct CellUpdate {
    pub(crate) sql: Option<Sql>,
    pub(crate) relations: Vec<(i32, Vec<Uuid>)>,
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
        if c.is_list() {
            relations.push((c.id, checked_targets(c, v)?));
            continue;
        }
        let p = sql.bind(checked_text(c, v)?);
        sets.push(format!("{} = {p}::{}", ident(&c.pg_name)?, cast(&c.kind)));
    }
    if sets.is_empty() {
        return Ok(CellUpdate {
            sql: None,
            relations,
        });
    }
    let p = sql.bind(Some(row.to_string()));
    sql.text = format!(
        "update {} set {} where object_id = {p}::uuid",
        ident(&table.pg_table)?,
        sets.join(", ")
    );
    Ok(CellUpdate {
        sql: Some(sql),
        relations,
    })
}

/// The values of a new row as `row_create` takes them, keyed by display name, without the
/// nulls, and the targets of its relation and file columns, which the database still has
/// to check.
pub(crate) type NewRow = (Map<String, Value>, Vec<(i32, Vec<Uuid>)>);

pub(crate) fn new_row_values(table: &Table, values: &Map<String, Value>) -> AppResult<NewRow> {
    let mut by_name = Map::new();
    let mut relations = Vec::new();
    for (key, v) in values {
        let c = column_of(table, key)?;
        // As in `update_sql`: rich text is written by the editor, through richtext_save.
        if c.kind == "richtext" {
            return Err(AppError::BadRequest(
                "rich text is edited in its editor".into(),
            ));
        }
        if c.is_list() {
            let ids = checked_targets(c, v)?;
            if !ids.is_empty() {
                by_name.insert(c.name.clone(), json!(ids));
                relations.push((c.id, ids));
            }
            continue;
        }
        match checked_text(c, v)? {
            // A choice goes in as its id, whatever form the request gave it in.
            Some(t) if c.kind == "choice" => {
                by_name.insert(c.name.clone(), json!(t.parse::<i32>().unwrap_or_default()));
            }
            Some(_) if !v.is_null() => {
                by_name.insert(c.name.clone(), v.clone());
            }
            _ => {}
        }
    }
    Ok((by_name, relations))
}

/// The most filters one request may carry: as many as a saved view may have.
pub const MAX_FILTERS: usize = 50;

/// The filters of a grid request: a JSON array of `{col, op, value, value2}`, at most
/// [`MAX_FILTERS`] of them. Every filter is a condition in the query, and conditions on
/// relations are subqueries: without a limit, one request costs what its sender likes.
pub fn parse_filters(raw: Option<&str>) -> AppResult<Vec<Filter>> {
    match raw.filter(|f| !f.trim().is_empty()) {
        Some(f) => {
            let filters: Vec<Filter> = serde_json::from_str(f)
                .map_err(|e| AppError::BadRequest(format!("invalid filters: {e}")))?;
            if filters.len() > MAX_FILTERS {
                return Err(AppError::BadRequest(format!(
                    "too many filters: at most {MAX_FILTERS}"
                )));
            }
            Ok(filters)
        }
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
