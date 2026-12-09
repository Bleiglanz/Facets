//! User tables and the tickets of a space as row sources: loading the catalog, and running
//! the queries that `model::rowsql` builds. Nothing here decides what a query says; the
//! queries are not cached as prepared statements, because adding or dropping a column
//! changes their result shape.

use crate::db::{AppError, AppResult};
pub use crate::model::rowsql::*;
use serde::Serialize;
use serde_json::{Map, Value, json};
use sqlx::{PgConnection, Row};
use uuid::Uuid;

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

/// id, name, pg_name, kind, target facet, target table, target table name, file, people,
/// the target facet's table and its primary column.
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
    Option<String>,
    Option<String>,
);

pub async fn columns(conn: &mut PgConnection, facet_id: i32) -> AppResult<Vec<Column>> {
    let rows: Vec<ColumnRow> = sqlx::query_as(
        "select c.id, c.name, c.pg_name, c.kind, c.target_facet, tf.owner_object, td.name,
                    coalesce(c.target_facet = facet('file'), false),
                    coalesce(c.target_facet = facet('principal'), false),
                    tf.pg_table,
                    (select tc.pg_name from column_def tc
                     where tc.facet_id = c.target_facet and tc.kind = 'text' and tc.dropped_at is null
                     order by tc.id limit 1)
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
            |(
                id,
                name,
                pg_name,
                kind,
                target_facet,
                target,
                target_name,
                file,
                people,
                target_table,
                target_primary,
            )| Column {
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
                target_table,
                target_primary,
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
    // Count with the same filters.
    let count = count_sql(table, q)?;
    let mut query = sqlx::query_scalar::<_, i64>(sqlx::AssertSqlSafe(count.text)).persistent(false);
    for p in count.params {
        query = query.bind(p);
    }
    let total = query.fetch_one(&mut *conn).await?;
    let paging = paging(q, total);
    let data = run_rows(conn, rows_sql(table, q, paging)?).await?;
    Ok(RowPage {
        last_page: paging.last_page,
        last_row: total,
        data,
    })
}

/// One live row of the table, or None when deleted or not visible.
pub async fn row(conn: &mut PgConnection, table: &Table, id: Uuid) -> AppResult<Option<RowData>> {
    Ok(run_rows(conn, row_sql(table, id)?)
        .await?
        .into_iter()
        .next())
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
    let update = update_sql(table, row, values)?;
    for (column, value) in &update.relations {
        check_relation(conn, table.column(*column)?, value, Some(row)).await?;
    }
    let mut query = sqlx::query(sqlx::AssertSqlSafe(update.sql.text)).persistent(false);
    for p in update.sql.params {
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
    let (by_name, relations) = new_row_values(table, values)?;
    for (column, value) in &relations {
        check_relation(conn, table.column(*column)?, value, None).await?;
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
    let name = clean_column_name(name)?;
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
