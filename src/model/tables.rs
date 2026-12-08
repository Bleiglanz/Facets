//! User tables: schema, rows, cell updates, columns, relation lookup.
//!
//! Queries against `row_<n>` tables are built at run time. Identifiers come only from the
//! catalog (`facet_def.pg_table`, `column_def.pg_name`), are checked against
//! `^[a-z_][a-z0-9_]*$` and double-quoted; requests name columns by `column_def.id`. Values
//! are always bound. The queries are not cached as prepared statements, because adding or
//! dropping a column changes their result shape.

use crate::db::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, Row};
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
        self.rights & 4 != 0
    }

    pub fn can_admin(&self) -> bool {
        self.rights & 8 != 0
    }
}

/// Loads a live table the caller can read, with its columns. None when not visible.
pub async fn load(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<Table>> {
    let row: Option<(Uuid, String, Option<Uuid>, i32, String, i32)> = sqlx::query_as(
        "select d.object_id, d.name, o.container_id, f.id, f.pg_table, my_rights(d.object_id)
         from datatable d
         join object o on o.id = d.object_id
         join facet_def f on f.id = d.row_facet
         where d.object_id = $1 and o.deleted_at is null",
    )
    .bind(id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((id, name, container_id, facet_id, pg_table, rights)) = row else {
        return Ok(None);
    };
    let columns = columns(conn, facet_id).await?;
    Ok(Some(Table {
        id,
        name,
        container_id,
        facet_id,
        pg_table,
        rights,
        columns,
        scope: None,
    }))
}

/// The tickets of a live space the caller can read, as a row source: the ticket facet's
/// columns from the catalog, limited to the space. None when the space is not visible.
pub async fn tickets_of(conn: &mut PgConnection, space: Uuid) -> AppResult<Option<Table>> {
    let row: Option<(String, Option<Uuid>, i32, String, i32)> = sqlx::query_as(
        "select s.name, o.container_id, f.id, f.pg_table, my_rights(s.object_id)
         from space s
         join object o on o.id = s.object_id
         join facet_def f on f.name = 'ticket'
         where s.object_id = $1 and o.deleted_at is null",
    )
    .bind(space)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((name, container_id, facet_id, pg_table, rights)) = row else {
        return Ok(None);
    };
    let mut columns = columns(conn, facet_id).await?;
    for c in &mut columns {
        if c.pg_name == "priority" {
            c.choices = PRIORITIES.iter().map(|p| p.to_string()).collect();
        }
    }
    Ok(Some(Table {
        id: space,
        name,
        container_id,
        facet_id,
        pg_table,
        rights,
        columns,
        scope: Some(space),
    }))
}

/// The ticket fields for a ticket whose space the caller cannot read (the ticket itself
/// was shared): the same columns, with no rights on the space.
pub async fn tickets_unscoped(conn: &mut PgConnection, space: Uuid) -> AppResult<Table> {
    let (facet_id, pg_table): (i32, String) =
        sqlx::query_as("select id, pg_table from facet_def where name = 'ticket'")
            .fetch_one(&mut *conn)
            .await?;
    let mut columns = columns(conn, facet_id).await?;
    for c in &mut columns {
        if c.pg_name == "priority" {
            c.choices = PRIORITIES.iter().map(|p| p.to_string()).collect();
        }
    }
    Ok(Table {
        id: space,
        name: String::new(),
        container_id: None,
        facet_id,
        pg_table,
        rights: 0,
        columns,
        scope: Some(space),
    })
}

/// A row source by id: a user table, or the tickets of a space.
pub async fn source(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<Table>> {
    match load(conn, id).await? {
        Some(t) => Ok(Some(t)),
        None => tickets_of(conn, id).await,
    }
}

/// id, name, pg_name, kind, target facet, target table, target table name.
type ColumnRow = (
    i32,
    String,
    String,
    String,
    Option<i32>,
    Option<Uuid>,
    Option<String>,
    bool,
    bool,
);

pub async fn columns(conn: &mut PgConnection, facet_id: i32) -> AppResult<Vec<Column>> {
    let rows: Vec<ColumnRow> = sqlx::query_as(
        "select c.id, c.name, c.pg_name, c.kind, c.target_facet, tf.owner_object, td.name,
                    coalesce(c.target_facet = facet('file'), false),
                    coalesce(c.target_facet = facet('principal'), false)
             from column_def c
             left join facet_def tf on tf.id = c.target_facet
             left join datatable td on td.object_id = tf.owner_object
             where c.facet_id = $1 and c.dropped_at is null
             order by c.id",
    )
    .bind(facet_id)
    .fetch_all(conn)
    .await?;
    let primary = rows.iter().find(|r| r.3 == "text").map(|r| r.0);
    Ok(rows
        .into_iter()
        .map(
            |(id, name, pg_name, kind, target_facet, target, target_name, file, people)| Column {
                file,
                people,
                choices: Vec::new(),
                primary: Some(id) == primary,
                id,
                name,
                pg_name,
                kind,
                target,
                target_name,
                target_facet,
            },
        )
        .collect())
}

/// The facet table, its primary column and the table id of a row's table.
pub async fn table_of_row(conn: &mut PgConnection, row: Uuid) -> AppResult<Option<Uuid>> {
    Ok(sqlx::query_scalar(
        "select f.owner_object from object o join facet_def f on f.id = o.facet_id
         where o.id = $1 and not f.is_system",
    )
    .bind(row)
    .fetch_optional(conn)
    .await?
    .flatten())
}

// ---------------------------------------------------------------------------
// Reading rows
// ---------------------------------------------------------------------------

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
struct Sql {
    text: String,
    params: Vec<Option<String>>,
}

impl Sql {
    fn bind(&mut self, v: Option<String>) -> String {
        self.params.push(v);
        format!("${}", self.params.len())
    }
}

fn like_escape(s: &str) -> String {
    s.replace('\\', "\\\\")
        .replace('%', "\\%")
        .replace('_', "\\_")
}

/// The SQL type a kind's values are cast to.
fn cast(kind: &str) -> &'static str {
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
async fn relation_exprs(conn: &mut PgConnection, table: &Table, alias: &str) -> AppResult<String> {
    let mut args = Vec::new();
    for c in table.columns.iter().filter(|c| c.kind == "relation") {
        let Some(tf) = c.target_facet else { continue };
        let target = target_info(conn, tf).await?;
        let col = format!("{alias}.{}", ident(&c.pg_name)?);
        let title = match &target.1 {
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
            tt = ident(&target.0)?,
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

/// (pg_table, primary pg_name) of a target facet.
pub(crate) async fn target_info(
    conn: &mut PgConnection,
    facet: i32,
) -> AppResult<(String, Option<String>)> {
    let pg_table: String = sqlx::query_scalar("select pg_table from facet_def where id = $1")
        .bind(facet)
        .fetch_one(&mut *conn)
        .await?;
    let primary: Option<String> = sqlx::query_scalar(
        "select pg_name from column_def where facet_id = $1 and kind = 'text' and dropped_at is null
         order by id limit 1",
    )
    .bind(facet)
    .fetch_optional(&mut *conn)
    .await?;
    Ok((pg_table, primary))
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
    let mut sql = Sql {
        text: String::new(),
        params: Vec::new(),
    };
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

#[derive(Serialize, Debug)]
pub struct RowPage {
    pub last_page: i64,
    pub last_row: i64,
    pub data: Vec<RowData>,
}

async fn run_rows(conn: &mut PgConnection, sql: Sql) -> AppResult<Vec<RowData>> {
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.text)).persistent(false);
    for p in sql.params {
        query = query.bind(p);
    }
    let rows = query.fetch_all(conn).await?;
    Ok(rows
        .into_iter()
        .map(|r| RowData {
            id: r.get("id"),
            cells: r.get("cells"),
            relations: r.get("relations"),
            meta: r.get("meta"),
        })
        .collect())
}

pub async fn rows(conn: &mut PgConnection, table: &Table, q: &RowQuery) -> AppResult<RowPage> {
    let t = ident(&table.pg_table)?;
    let mut sql = Sql {
        text: String::new(),
        params: Vec::new(),
    };
    let wh = where_clause(table, q, &mut sql)?;

    // Count with the same filters.
    let mut count = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(format!(
        "select count(*) from {t} r join object o on o.id = r.object_id {STATE_JOIN} where {wh}"
    )))
    .persistent(false);
    for p in &sql.params {
        count = count.bind(p.clone());
    }
    let total = count.fetch_one(&mut *conn).await?;

    let mut order = Vec::new();
    for (key, asc) in &q.sorts {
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
                    match c.target_facet {
                        Some(tf) => {
                            let (tt, tp) = target_info(conn, tf).await?;
                            match tp {
                                Some(p) => format!(
                                    "(select t.{} from {} t where t.object_id = {plain})",
                                    ident(&p)?,
                                    ident(&tt)?,
                                ),
                                None => plain,
                            }
                        }
                        None => plain,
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
    let order = order.join(", ");
    let size = q.size.clamp(1, q.cap.unwrap_or(200).clamp(1, 2000));
    let page = q.page.max(1);
    let last_page = ((total + size - 1) / size).max(1);
    let limit = sql.bind(Some(size.to_string()));
    let offset = sql.bind(Some(((page - 1) * size).to_string()));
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
        rels = relation_exprs(conn, table, "r").await?,
    );
    let data = run_rows(conn, sql).await?;
    Ok(RowPage {
        last_page,
        last_row: total,
        data,
    })
}

/// One live row of the table, or None when deleted or not visible.
pub async fn row(conn: &mut PgConnection, table: &Table, id: Uuid) -> AppResult<Option<RowData>> {
    let t = ident(&table.pg_table)?;
    let mut sql = Sql {
        text: String::new(),
        params: Vec::new(),
    };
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
        rels = relation_exprs(conn, table, "r").await?,
    );
    Ok(run_rows(conn, sql).await?.into_iter().next())
}

/// The title of a row: its primary column's value.
pub fn row_title(table: &Table, row: &RowData) -> String {
    table
        .primary()
        .and_then(|p| row.cells.get(p.id.to_string()))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

/// The title of any row by id (for trash and activity), or None if not readable.
pub async fn title_of_row(conn: &mut PgConnection, row: Uuid) -> AppResult<Option<String>> {
    let Some(table_id) = table_of_row(conn, row).await? else {
        return Ok(None);
    };
    let facet: Option<(i32, String)> = sqlx::query_as(
        "select f.id, f.pg_table from datatable d join facet_def f on f.id = d.row_facet
         where d.object_id = $1",
    )
    .bind(table_id)
    .fetch_optional(&mut *conn)
    .await?;
    let Some((facet, pg_table)) = facet else {
        return Ok(None);
    };
    let primary = target_info(conn, facet).await?.1;
    let Some(p) = primary else {
        return Ok(Some(String::new()));
    };
    let sql = format!(
        "select coalesce({}, '') from {} where object_id = $1",
        ident(&p)?,
        ident(&pg_table)?
    );
    Ok(sqlx::query_scalar(sqlx::AssertSqlSafe(sql))
        .persistent(false)
        .bind(row)
        .fetch_optional(conn)
        .await?)
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// Checks a relation value: the target row must be a live, readable row of the target table.
/// A file column takes only a file that is attached to the row itself.
async fn check_relation(
    conn: &mut PgConnection,
    c: &Column,
    value: &Option<String>,
    row: Option<Uuid>,
) -> AppResult<()> {
    let Some(v) = value else { return Ok(()) };
    let ok: bool = sqlx::query_scalar(
        "select exists (select 1 from object where id = $1::uuid and facet_id = $2 and deleted_at is null
                        and (not $3 or container_id = $4)
                        and (not $5 or exists (select 1 from principal p
                                               where p.object_id = $1::uuid and p.kind = 'user')))",
    )
    .bind(v)
    .bind(c.target_facet)
    .bind(c.file)
    .bind(row)
    .bind(c.people)
    .fetch_one(conn)
    .await?;
    if !ok && c.people {
        return Err(AppError::Rule("Choose a person".into()));
    }
    if !ok {
        return Err(AppError::Rule(if c.file {
            "The file is not attached to this row".into()
        } else {
            "The linked row does not exist".into()
        }));
    }
    Ok(())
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

/// Updates cells: `{ "<column id>": value }`.
pub async fn update_cells(
    conn: &mut PgConnection,
    table: &Table,
    row: Uuid,
    values: &Map<String, Value>,
) -> AppResult<()> {
    if values.is_empty() {
        return Ok(());
    }
    // Visible row of this table?
    let in_table: bool = sqlx::query_scalar(
        "select exists (select 1 from object where id = $1 and facet_id = $2 and deleted_at is null
                        and ($3::uuid is null or container_id = $3))",
    )
    .bind(row)
    .bind(table.facet_id)
    .bind(table.scope)
    .fetch_one(&mut *conn)
    .await?;
    if !in_table {
        return Err(AppError::NotFound);
    }
    let mut sql = Sql {
        text: String::new(),
        params: Vec::new(),
    };
    let mut sets = Vec::new();
    for (key, v) in values {
        let id: i32 = key
            .parse()
            .map_err(|_| AppError::BadRequest(format!("unknown column {key}")))?;
        let c = table.column(id)?;
        if c.kind == "richtext" {
            return Err(AppError::BadRequest(
                "rich text is edited in its editor".into(),
            ));
        }
        let text = checked_text(c, v)?;
        if c.kind == "relation" {
            check_relation(conn, c, &text, Some(row)).await?;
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
    let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.text)).persistent(false);
    for p in sql.params {
        query = query.bind(p);
    }
    let n = query.execute(conn).await?.rows_affected();
    if n == 0 {
        // Visible but RLS refused the update: no write right.
        return Err(AppError::Forbidden);
    }
    Ok(())
}

/// Creates a row; `values` are keyed by column id and passed to `row_create` by display name.
pub async fn create_row(
    conn: &mut PgConnection,
    table: &Table,
    values: &Map<String, Value>,
) -> AppResult<Uuid> {
    if table.is_tickets() {
        // A ticket is created by its function, with its title; the rest are cell updates.
        let title_col = table.primary().map(|c| c.id.to_string());
        let title = title_col
            .as_ref()
            .and_then(|k| values.get(k))
            .and_then(Value::as_str)
            .unwrap_or_default();
        let title = crate::model::nodes::clean_title(title)?;
        let id: Uuid = sqlx::query_scalar("select ticket_create($1, $2)")
            .bind(table.id)
            .bind(&title)
            .fetch_one(&mut *conn)
            .await?;
        let rest: Map<String, Value> = values
            .iter()
            .filter(|(k, v)| Some(*k) != title_col.as_ref() && !v.is_null())
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        update_cells(conn, table, id, &rest).await?;
        return Ok(id);
    }
    let mut by_name = Map::new();
    for (key, v) in values {
        let id: i32 = key
            .parse()
            .map_err(|_| AppError::BadRequest(format!("unknown column {key}")))?;
        let c = table.column(id)?;
        let text = value_text(&c.kind, v)?;
        if c.kind == "relation" {
            check_relation(conn, c, &text, None).await?;
        }
        if !v.is_null() {
            by_name.insert(c.name.clone(), v.clone());
        }
    }
    Ok(sqlx::query_scalar("select row_create($1, $2)")
        .bind(table.id)
        .bind(Value::Object(by_name))
        .fetch_one(conn)
        .await?)
}

pub async fn add_column(
    conn: &mut PgConnection,
    table: &Table,
    name: &str,
    kind: &str,
    target: Option<Uuid>,
) -> AppResult<i32> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::Rule("The column needs a name".into()));
    }
    if name.chars().count() > 100 {
        return Err(AppError::Rule("The column name is too long".into()));
    }
    if table.is_tickets() {
        return Err(AppError::Rule(
            "The fields of tickets are the same in every space and are not changed here".into(),
        ));
    }
    if !table.can_admin() {
        return Err(AppError::Forbidden);
    }
    if kind == "file" {
        // A relation to the file facet; `facet_add_column` checks the admin right again.
        return Ok(sqlx::query_scalar(
            "select facet_add_column($1, $2, 'relation', facet('file'))",
        )
        .bind(table.facet_id)
        .bind(name)
        .fetch_one(conn)
        .await?);
    }
    if !KINDS.contains(&kind) {
        return Err(AppError::BadRequest("unknown column kind".into()));
    }
    if kind == "relation" {
        let Some(t) = target else {
            return Err(AppError::Rule("Choose the table to link to".into()));
        };
        if load(conn, t).await?.is_none() {
            return Err(AppError::Rule("The table to link to does not exist".into()));
        }
    }
    if !table.can_admin() {
        return Err(AppError::Forbidden);
    }
    Ok(
        sqlx::query_scalar("select datatable_add_column($1, $2, $3, $4)")
            .bind(table.id)
            .bind(name)
            .bind(kind)
            .bind(if kind == "relation" { target } else { None })
            .fetch_one(conn)
            .await?,
    )
}

/// The table a column belongs to, if the caller can see that table.
pub async fn table_of_column(conn: &mut PgConnection, column: i32) -> AppResult<Table> {
    let owner: Option<Uuid> = sqlx::query_scalar(
        "select f.owner_object from column_def c join facet_def f on f.id = c.facet_id
         where c.id = $1 and c.dropped_at is null and not f.is_system",
    )
    .bind(column)
    .fetch_optional(&mut *conn)
    .await?
    .flatten();
    let Some(owner) = owner else {
        return Err(AppError::NotFound);
    };
    load(conn, owner).await?.ok_or(AppError::NotFound)
}

pub async fn rename_column(conn: &mut PgConnection, column: i32, name: &str) -> AppResult<()> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::Rule("The column needs a name".into()));
    }
    table_of_column(conn, column).await?;
    sqlx::query("select facet_rename_column($1, $2)")
        .bind(column)
        .bind(name)
        .execute(conn)
        .await?;
    Ok(())
}

pub async fn drop_column(conn: &mut PgConnection, column: i32) -> AppResult<()> {
    let table = table_of_column(conn, column).await?;
    if table.primary().is_some_and(|p| p.id == column) {
        return Err(AppError::Rule(
            "The primary column cannot be deleted".into(),
        ));
    }
    sqlx::query("select facet_drop_column($1)")
        .bind(column)
        .execute(conn)
        .await?;
    Ok(())
}

/// Candidate rows for a relation cell: live, readable rows of the target table.
pub async fn lookup(
    conn: &mut PgConnection,
    table: &Table,
    column: i32,
    q: &str,
    row: Option<Uuid>,
) -> AppResult<Value> {
    let c = table.column(column)?;
    if c.kind != "relation" {
        return Err(AppError::BadRequest("not a relation column".into()));
    }
    let Some(tf) = c.target_facet else {
        return Ok(json!([]));
    };
    let (tt, tp) = target_info(conn, tf).await?;
    let title = match &tp {
        Some(p) => format!("coalesce(t.{}, '')", ident(p)?),
        None => "''".into(),
    };
    let sql = format!(
        "select t.object_id, {title} as title from {} t join object o on o.id = t.object_id
         where o.deleted_at is null and ($1 = '' or {title} ilike $2)
           and (not $3 or o.container_id = $4){people}
         order by lower({title}), o.created_at limit 25",
        ident(&tt)?,
        people = if c.people { " and t.kind = 'user'" } else { "" },
    );
    let q = q.trim();
    let rows: Vec<(Uuid, String)> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .persistent(false)
        .bind(q)
        .bind(format!("%{}%", like_escape(q)))
        .bind(c.file)
        .bind(row)
        .fetch_all(conn)
        .await?;
    Ok(Value::Array(
        rows.into_iter()
            .map(|(id, title)| json!({ "id": id, "title": title }))
            .collect(),
    ))
}

/// Tables the caller can read, for the relation target picker.
pub async fn readable_tables(conn: &mut PgConnection) -> AppResult<Vec<(Uuid, String)>> {
    Ok(sqlx::query_as(
        "select d.object_id, d.name from datatable d join object o on o.id = d.object_id
         where o.deleted_at is null order by lower(d.name), o.created_at",
    )
    .fetch_all(conn)
    .await?)
}

pub async fn incomplete(conn: &mut PgConnection, table: Uuid) -> AppResult<bool> {
    Ok(sqlx::query_scalar("select scope_incomplete($1)")
        .bind(table)
        .fetch_one(conn)
        .await?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identifiers_are_validated() {
        assert_eq!(ident("row_12").unwrap(), "\"row_12\"");
        assert_eq!(ident("c_3").unwrap(), "\"c_3\"");
        assert!(ident("Row").is_err());
        assert!(ident("x\"; drop").is_err());
        assert!(ident("1abc").is_err());
        assert!(ident("").is_err());
    }

    #[test]
    fn values_are_typed() {
        assert_eq!(value_text("integer", &json!(3)).unwrap(), Some("3".into()));
        assert!(value_text("integer", &json!(3.5)).is_err());
        assert_eq!(value_text("integer", &json!("")).unwrap(), None);
        assert_eq!(
            value_text("boolean", &json!(true)).unwrap(),
            Some("true".into())
        );
        assert!(value_text("boolean", &json!("yes")).is_err());
        assert!(value_text("relation", &json!("nope")).is_err());
        assert_eq!(value_text("text", &Value::Null).unwrap(), None);
        assert_eq!(like_escape("50%_a\\"), "50\\%\\_a\\\\");
    }
}
