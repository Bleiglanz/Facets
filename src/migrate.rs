//! Migration runner. Applies the embedded `sql/[0-8]*.sql` files in name order.
//! Each file carries its own `begin; … commit;` and is sent unchanged over the simple
//! query protocol.

use crate::migrate_plan as plan;
use anyhow::{Context, Result, bail};
use sqlx::{Connection, PgConnection};

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/migrations.rs"));
}

pub fn files() -> &'static [(&'static str, &'static str)] {
    embedded::MIGRATIONS
}

/// Advisory lock key ("facets" in ASCII).
const LOCK_KEY: i64 = 0x0000_6661_6365_7473;

/// Applies all pending migrations. Returns the names of the files applied.
pub async fn run(url: &str) -> Result<Vec<String>> {
    run_with(url, true).await
}

/// Test harnesses on PostgreSQL older than 18 (with the uuidv7 shim installed) skip the
/// version check. Never used by `facets migrate` or any deployment path.
pub async fn run_unchecked_version(url: &str) -> Result<Vec<String>> {
    run_with(url, false).await
}

async fn run_with(url: &str, check_version: bool) -> Result<Vec<String>> {
    let mut conn = PgConnection::connect(url)
        .await
        .context("cannot connect with MIGRATE_DATABASE_URL")?;
    check(&mut conn, check_version).await?;

    sqlx::query("select pg_advisory_lock($1)")
        .bind(LOCK_KEY)
        .execute(&mut conn)
        .await?;
    let result = apply(&mut conn).await;
    let _ = sqlx::query("select pg_advisory_unlock($1)")
        .bind(LOCK_KEY)
        .execute(&mut conn)
        .await;
    result
}

async fn check(conn: &mut PgConnection, check_version: bool) -> Result<()> {
    let v: String = sqlx::query_scalar("select current_setting('server_version_num')")
        .fetch_one(&mut *conn)
        .await?;
    if check_version && v.parse::<i64>().unwrap_or(0) < 180000 {
        bail!("PostgreSQL 18 or newer is required (server version number {v})");
    }
    let schema: Option<String> = sqlx::query_scalar("select current_schema()")
        .fetch_one(&mut *conn)
        .await?;
    if schema.as_deref() != Some("facets") {
        bail!(
            "current_schema() is {schema:?}, expected \"facets\": run deploy/init-db.sh, \
             which sets the search_path of the roles"
        );
    }
    Ok(())
}

async fn apply(conn: &mut PgConnection) -> Result<Vec<String>> {
    sqlx::raw_sql(
        "create table if not exists schema_migration (
           name text primary key,
           applied_at timestamptz not null default now())",
    )
    .execute(&mut *conn)
    .await?;
    // The application role checks for pending migrations at startup.
    sqlx::raw_sql("grant select on schema_migration to app_user")
        .execute(&mut *conn)
        .await?;
    let done: Vec<String> = sqlx::query_scalar("select name from schema_migration")
        .fetch_all(&mut *conn)
        .await?;
    let mut applied = Vec::new();
    let names: Vec<&str> = files().iter().map(|(n, _)| *n).collect();
    let foreign = plan::foreign(&names, &done);
    if !foreign.is_empty() {
        bail!(plan::foreign_message(&foreign));
    }
    let todo = plan::pending(&names, &done);
    for (name, sql) in files().iter().filter(|(n, _)| todo.contains(n)) {
        tracing::info!(file = name, "applying migration");
        sqlx::raw_sql(sqlx::AssertSqlSafe(*sql))
            .execute(&mut *conn)
            .await
            .with_context(|| format!("migration {name} failed"))?;
        sqlx::query("insert into schema_migration (name) values ($1)")
            .bind(name)
            .execute(&mut *conn)
            .await?;
        applied.push(name.to_string());
    }
    Ok(applied)
}

/// Names of embedded migrations not yet recorded in `schema_migration`.
/// Works with the application role, which can read the table only if it exists and is granted;
/// a missing table counts as everything pending.
pub async fn pending(pool: &sqlx::PgPool) -> Result<Vec<String>> {
    let done: Vec<String> = match sqlx::query_scalar("select name from schema_migration")
        .fetch_all(pool)
        .await
    {
        Ok(v) => v,
        Err(sqlx::Error::Database(e)) if e.code().as_deref() == Some("42P01") => Vec::new(),
        Err(e) => return Err(e.into()),
    };
    let names: Vec<&str> = files().iter().map(|(n, _)| *n).collect();
    let foreign = plan::foreign(&names, &done);
    if !foreign.is_empty() {
        bail!(plan::foreign_message(&foreign));
    }
    Ok(plan::pending(&names, &done)
        .into_iter()
        .map(str::to_string)
        .collect())
}
