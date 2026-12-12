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
    let columns = columns(conn, facet_id).await?;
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
    let columns = columns(conn, facet_id).await?;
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

/// id, name, pg_name, kind, target facet, target table, target table name, multi, people,
/// title role.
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
    bool,
);

pub async fn columns(conn: &mut PgConnection, facet_id: i32) -> AppResult<Vec<Column>> {
    let rows: Vec<ColumnRow> = sqlx::query_as(
        "select c.id, c.name, c.pg_name, c.kind, c.target_facet, tf.owner_object, td.name,
                    c.multi,
                    coalesce(c.target_facet = facet('principal'), false),
                    coalesce(c.role = 'title', false)
             from column_def c
             left join facet_def tf on tf.id = c.target_facet
             left join datatable td on td.object_id = tf.owner_object
             where c.facet_id = $1 and c.dropped_at is null
             order by c.id",
    )
    .bind(facet_id)
    .fetch_all(&mut *conn)
    .await?;
    let options: Vec<(i32, i32, String, String)> = sqlx::query_as(
        "select ch.column_id, ch.id, ch.label, ch.color
         from column_choice ch join column_def c on c.id = ch.column_id
         where c.facet_id = $1 and c.dropped_at is null
         order by ch.position, ch.id",
    )
    .bind(facet_id)
    .fetch_all(conn)
    .await?;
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
                multi,
                people,
                primary,
            )| {
                Column {
                    file: kind == "file",
                    people,
                    multi,
                    choices: options
                        .iter()
                        .filter(|o| o.0 == id)
                        .map(|(_, id, label, color)| Choice {
                            id: *id,
                            label: label.clone(),
                            color: color.clone(),
                        })
                        .collect(),
                    primary,
                    id,
                    name,
                    pg_name,
                    kind,
                    target,
                    target_name,
                    target_facet,
                }
            },
        )
        .collect())
}

/// The table id of a row's table.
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
            tags: r.get("tags"),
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

/// The title of any row by id (for sharing and references), or None if not readable. The
/// master row carries it.
pub async fn title_of_row(conn: &mut PgConnection, row: Uuid) -> AppResult<Option<String>> {
    Ok(sqlx::query_scalar(
        "select o.title from object o join facet_def f on f.id = o.facet_id
         where o.id = $1 and not f.is_system",
    )
    .bind(row)
    .fetch_optional(conn)
    .await?)
}

// ---------------------------------------------------------------------------
// Writing
// ---------------------------------------------------------------------------

/// Checks the targets a relation or file cell gains: each must be a live, readable object
/// of the target kind. A file column takes only files attached to the row itself, a column
/// of people only users. Targets the cell holds already are not checked again: one the
/// caller cannot read was not offered to them and stays (`relation_set` keeps it).
async fn check_relation(
    conn: &mut PgConnection,
    c: &Column,
    targets: &[Uuid],
    row: Option<Uuid>,
) -> AppResult<()> {
    if targets.is_empty() {
        return Ok(());
    }
    let bad: i64 = sqlx::query_scalar(
        "select count(*) from unnest($1::uuid[]) t (id)
         where not exists (select 1 from edge e
                           where e.src = $4 and e.src_column = $6 and e.kind = 'relation'
                             and e.dst = t.id)
           and not exists (
             select 1 from object o
             where o.id = t.id and o.facet_id = $2 and o.deleted_at is null
               and (not $3 or o.container_id = $4)
               and (not $5 or exists (select 1 from principal p
                                      where p.object_id = t.id and p.kind = 'user')))",
    )
    .bind(targets)
    .bind(c.target_facet)
    .bind(c.file)
    .bind(row)
    .bind(c.people)
    .bind(c.id)
    .fetch_one(conn)
    .await?;
    if bad == 0 {
        return Ok(());
    }
    Err(AppError::Rule(if c.people {
        "Choose a person".into()
    } else if c.file {
        "The file is not attached to this row".into()
    } else {
        "The linked row does not exist".into()
    }))
}

/// Updates cells: `{ "<column id>": value }`. A relation or file cell takes the list of
/// its targets and is written by `relation_set`.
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
    for (column, targets) in &update.relations {
        check_relation(conn, table.column(*column)?, targets, Some(row)).await?;
    }
    if let Some(sql) = update.sql {
        let mut query = sqlx::query(sqlx::AssertSqlSafe(sql.text)).persistent(false);
        for p in sql.params {
            query = query.bind(p);
        }
        let n = query.execute(&mut *conn).await?.rows_affected();
        if n == 0 {
            // Visible but RLS refused the update: no write right.
            return Err(AppError::Forbidden);
        }
    }
    for (column, targets) in &update.relations {
        // Checks the write right itself and answers "permission denied" without it.
        sqlx::query("select relation_set($1, $2, $3)")
            .bind(row)
            .bind(column)
            .bind(targets)
            .execute(&mut *conn)
            .await?;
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
    for (column, targets) in &relations {
        check_relation(conn, table.column(*column)?, targets, None).await?;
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
    multi: bool,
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
    // The database checks the admin right again; a file column holds a list by itself.
    Ok(
        sqlx::query_scalar("select datatable_add_column($1, $2, $3, $4, $5)")
            .bind(table.id)
            .bind(name)
            .bind(kind)
            .bind(if kind == "relation" { target } else { None })
            .bind(kind == "relation" && multi)
            .fetch_one(conn)
            .await?,
    )
}

// ---------------------------------------------------------------------------
// The options of a choice column
// ---------------------------------------------------------------------------

fn clean_choice(label: &str, color: &str) -> AppResult<(String, String)> {
    let label = label.trim();
    if label.is_empty() {
        return Err(AppError::Rule("The option needs a name".into()));
    }
    if label.chars().count() > 80 {
        return Err(AppError::Rule(
            "The name is too long (80 characters at most)".into(),
        ));
    }
    if !CHOICE_COLORS.contains(&color) {
        return Err(AppError::BadRequest("unknown colour".into()));
    }
    Ok((label.to_string(), color.to_string()))
}

/// The choice column of a user table the caller can see.
async fn choice_column(conn: &mut PgConnection, column: i32) -> AppResult<Table> {
    let table = table_of_column(conn, column).await?;
    if table.column(column)?.kind != "choice" {
        return Err(AppError::BadRequest("not a select column".into()));
    }
    Ok(table)
}

/// The options of a select column, in their order.
pub async fn choices(conn: &mut PgConnection, column: i32) -> AppResult<Vec<Choice>> {
    let table = choice_column(conn, column).await?;
    Ok(table.column(column)?.choices.clone())
}

pub async fn choice_add(
    conn: &mut PgConnection,
    column: i32,
    label: &str,
    color: &str,
) -> AppResult<i32> {
    let (label, color) = clean_choice(label, color)?;
    let table = choice_column(conn, column).await?;
    if table.column(column)?.choices.len() >= 100 {
        return Err(AppError::Rule(
            "A select column has 100 options at most".into(),
        ));
    }
    Ok(sqlx::query_scalar("select choice_add($1, $2, $3)")
        .bind(column)
        .bind(label)
        .bind(color)
        .fetch_one(conn)
        .await?)
}

/// The column of an option of a user table the caller can see.
async fn column_of_choice(conn: &mut PgConnection, choice: i32) -> AppResult<(Table, i32)> {
    let column: Option<i32> =
        sqlx::query_scalar("select column_id from column_choice where id = $1")
            .bind(choice)
            .fetch_optional(&mut *conn)
            .await?;
    let Some(column) = column else {
        return Err(AppError::NotFound);
    };
    Ok((table_of_column(conn, column).await?, column))
}

/// Renames and recolours an option; its place among the options stays.
pub async fn choice_update(
    conn: &mut PgConnection,
    choice: i32,
    label: &str,
    color: &str,
) -> AppResult<()> {
    let (label, color) = clean_choice(label, color)?;
    column_of_choice(conn, choice).await?;
    sqlx::query(
        "select choice_update($1, $2, $3, (select position from column_choice where id = $1))",
    )
    .bind(choice)
    .bind(label)
    .bind(color)
    .execute(conn)
    .await?;
    Ok(())
}

/// Puts the options of a column into the order given; options left out keep their order
/// after those named.
pub async fn choice_order(conn: &mut PgConnection, column: i32, order: &[i32]) -> AppResult<()> {
    let table = choice_column(conn, column).await?;
    let c = table.column(column)?;
    let mut ids: Vec<i32> = Vec::new();
    for id in order {
        if !c.choices.iter().any(|ch| ch.id == *id) {
            return Err(AppError::BadRequest("not an option of this column".into()));
        }
        if !ids.contains(id) {
            ids.push(*id);
        }
    }
    ids.extend(
        c.choices
            .iter()
            .map(|ch| ch.id)
            .filter(|id| !order.contains(id)),
    );
    for (i, id) in ids.iter().enumerate() {
        let ch = c
            .choices
            .iter()
            .find(|ch| ch.id == *id)
            .ok_or(AppError::NotFound)?;
        sqlx::query("select choice_update($1, $2, $3, $4)")
            .bind(id)
            .bind(&ch.label)
            .bind(&ch.color)
            .bind(i as i32 + 1)
            .execute(&mut *conn)
            .await?;
    }
    Ok(())
}

/// Removes an option. The database refuses one that rows still use, and says how many.
pub async fn choice_remove(conn: &mut PgConnection, choice: i32) -> AppResult<()> {
    column_of_choice(conn, choice).await?;
    sqlx::query("select choice_remove($1)")
        .bind(choice)
        .execute(conn)
        .await?;
    Ok(())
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

/// Candidates for a relation or file cell: live, readable objects of the target kind, by
/// their title. A file column offers the files attached to the row, a column of people
/// offers users.
pub async fn lookup(
    conn: &mut PgConnection,
    table: &Table,
    column: i32,
    q: &str,
    row: Option<Uuid>,
) -> AppResult<Value> {
    let c = table.column(column)?;
    if !c.is_list() {
        return Err(AppError::BadRequest("not a relation column".into()));
    }
    let q = q.trim();
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "select o.id, o.title from object o
         where o.facet_id = $1 and o.deleted_at is null and ($2 = '' or o.title ilike $3)
           and (not $4 or o.container_id = $5)
           and (not $6 or exists (select 1 from principal p
                                  where p.object_id = o.id and p.kind = 'user'))
         order by lower(o.title), o.created_at limit 25",
    )
    .bind(c.target_facet)
    .bind(q)
    .bind(format!("%{}%", like_escape(q)))
    .bind(c.file)
    .bind(row)
    .bind(c.people)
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
