//! The data set, created through the application's own SQL functions as the master:
//! users, spaces, channels (one of them with every user as reader), a table of 100,000
//! rows and ten columns with 2 % of the rows restricted to a single user, a dashboard
//! document with ten embedded charts on that table, documents and tickets.

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::json;
use sqlx::postgres::PgPoolOptions;
use sqlx::{PgPool, Postgres, Transaction};
use std::time::Instant;
use uuid::Uuid;
use yrs::types::xml::{XmlElementPrelim, XmlFragment, XmlTextPrelim};
use yrs::{Transact, Xml};

pub const PASSWORD: &str = "load-test-password-1";
pub const SPACES: usize = 20;
pub const CHANNELS: usize = 50;
pub const ROWS: usize = 100_000;
pub const DOCUMENTS: usize = 5_000;
pub const TICKETS: usize = 20_000;
pub const CHARTS: usize = 10;
/// Documents that several users type in at once.
pub const SHARED_DOCS: usize = 50;
/// How many ids of each kind the simulated users pick from.
const SAMPLE: usize = 2_000;

/// Words the generated titles and texts are made of, and that users search for.
pub const WORDS: [&str; 40] = [
    "Bericht",
    "Rechnung",
    "Planung",
    "Vertrag",
    "Angebot",
    "Lieferung",
    "Kunde",
    "Projekt",
    "Zeitplan",
    "Budget",
    "Protokoll",
    "Entwurf",
    "Umsatz",
    "Freigabe",
    "Wartung",
    "Prüfung",
    "Lösung",
    "Antrag",
    "Besprechung",
    "Quartal",
    "report",
    "invoice",
    "planning",
    "contract",
    "offer",
    "delivery",
    "customer",
    "project",
    "schedule",
    "budget",
    "minutes",
    "draft",
    "revenue",
    "release",
    "maintenance",
    "review",
    "solution",
    "request",
    "meeting",
    "quarter",
];

#[derive(Serialize, Deserialize, Clone)]
pub struct Data {
    pub password: String,
    /// Name and id of every user.
    pub users: Vec<(String, Uuid)>,
    pub spaces: Vec<Uuid>,
    /// Every channel but the large one, with the index of its space.
    pub channels: Vec<Uuid>,
    /// Every user reads it; the first user posts into it.
    pub large_channel: Uuid,
    pub table: Uuid,
    /// The text column the users edit.
    pub edit_column: i32,
    pub rows: Vec<Uuid>,
    pub dashboard: Uuid,
    pub charts: Vec<Uuid>,
    pub docs: Vec<Uuid>,
    pub shared_docs: Vec<Uuid>,
    pub tickets: Vec<Uuid>,
    /// The rich-text column of documents.
    pub body_column: i32,
}

type Tx = Transaction<'static, Postgres>;

async fn begin(pool: &PgPool) -> Result<Tx> {
    let mut tx = pool.begin().await?;
    sqlx::query("select set_config('app.principal', system_principal()::text, true)")
        .execute(&mut *tx)
        .await?;
    Ok(tx)
}

fn word(i: usize, salt: usize) -> &'static str {
    WORDS[(i.wrapping_mul(2_654_435_761) ^ salt.wrapping_mul(40_503)) % WORDS.len()]
}

fn sentence(i: usize, words: usize) -> String {
    (0..words)
        .map(|w| word(i + w * 7, w))
        .collect::<Vec<_>>()
        .join(" ")
}

/// Every `step`-th element, at most `SAMPLE` of them.
fn sample(ids: &[Uuid]) -> Vec<Uuid> {
    let step = (ids.len() / SAMPLE).max(1);
    ids.iter().step_by(step).take(SAMPLE).copied().collect()
}

pub async fn seed(database_url: &str, users: usize) -> Result<Data> {
    let pool = PgPoolOptions::new()
        .max_connections(4)
        .connect(database_url)
        .await
        .context("connecting to the database")?;
    let started = Instant::now();
    let note = |what: &str| eprintln!("[{:>5.0?}] {what}", started.elapsed());

    // Users: one password for all, hashed once.
    let hash = facets::auth::password::hash(PASSWORD)?;
    let mut tx = begin(&pool).await?;
    let everyone: Uuid = sqlx::query_scalar("select everyone_principal()")
        .fetch_one(&mut *tx)
        .await?;
    let mut people = Vec::with_capacity(users);
    for i in 0..users {
        let name = format!("load{i:04}");
        let id: Uuid = sqlx::query_scalar("select principal_create('user', $1)")
            .bind(&name)
            .fetch_one(&mut *tx)
            .await?;
        sqlx::query("select auth_set_password($1, $2)")
            .bind(id)
            .bind(&hash)
            .execute(&mut *tx)
            .await?;
        people.push((name, id));
    }
    tx.commit().await?;
    note(&format!("{users} users"));

    // Spaces that everyone may edit, and the channels in them.
    let mut tx = begin(&pool).await?;
    let mut spaces = Vec::new();
    for i in 0..SPACES {
        let id: Uuid = sqlx::query_scalar("select space_create($1)")
            .bind(format!("Load space {:02}", i + 1))
            .fetch_one(&mut *tx)
            .await?;
        sqlx::query("select acl_override($1)")
            .bind(id)
            .execute(&mut *tx)
            .await?;
        sqlx::query("select acl_grant($1, $2, 7)")
            .bind(id)
            .bind(everyone)
            .execute(&mut *tx)
            .await?;
        spaces.push(id);
    }
    let mut channels = Vec::new();
    for i in 0..CHANNELS - 1 {
        let id: Uuid = sqlx::query_scalar("select channel_create($1, $2)")
            .bind(spaces[i % SPACES])
            .bind(format!("team-{:02}", i + 1))
            .fetch_one(&mut *tx)
            .await?;
        channels.push(id);
    }
    // The large channel: everyone reads, the first user writes.
    let large: Uuid = sqlx::query_scalar("select channel_create($1, 'announcements')")
        .bind(spaces[0])
        .fetch_one(&mut *tx)
        .await?;
    for sql in [
        "select acl_override($1)",
        "select acl_set_inherits($1, false)",
    ] {
        sqlx::query(sql).bind(large).execute(&mut *tx).await?;
    }
    sqlx::query("select acl_grant($1, $2, 1)")
        .bind(large)
        .bind(everyone)
        .execute(&mut *tx)
        .await?;
    sqlx::query("select acl_grant($1, $2, 7)")
        .bind(large)
        .bind(people[0].1)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    note(&format!("{SPACES} spaces, {CHANNELS} channels"));

    // The table: "Name" and nine more columns.
    let mut tx = begin(&pool).await?;
    let table: Uuid = sqlx::query_scalar("select datatable_create($1, 'Orders')")
        .bind(spaces[1])
        .fetch_one(&mut *tx)
        .await?;
    let facet: i32 = sqlx::query_scalar("select row_facet from datatable where object_id = $1")
        .bind(table)
        .fetch_one(&mut *tx)
        .await?;
    let mut columns = std::collections::BTreeMap::new();
    for (name, kind) in [
        // The first text column is the title of a row, as in a table made in the browser.
        ("Name", "text"),
        ("Customer", "text"),
        ("Region", "text"),
        ("Note", "text"),
        ("Quantity", "integer"),
        ("Amount", "numeric"),
        ("Paid", "boolean"),
        ("Ordered", "date"),
        ("Shipped", "timestamp"),
        ("Stage", "choice"),
    ] {
        let id: i32 = sqlx::query_scalar("select facet_add_column($1, $2, $3)")
            .bind(facet)
            .bind(name)
            .bind(kind)
            .fetch_one(&mut *tx)
            .await?;
        columns.insert(name, id);
    }
    let mut stages = Vec::new();
    for (label, color) in [
        ("New", "gray"),
        ("Confirmed", "blue"),
        ("Packed", "amber"),
        ("Shipped", "green"),
        ("Returned", "red"),
    ] {
        let id: i32 = sqlx::query_scalar("select choice_add($1, $2, $3)")
            .bind(columns["Stage"])
            .bind(label)
            .bind(color)
            .fetch_one(&mut *tx)
            .await?;
        stages.push(id);
    }
    tx.commit().await?;

    let regions = ["North", "South", "East", "West", "Central"];
    let mut rows = Vec::with_capacity(ROWS);
    for chunk in 0..ROWS / 1000 {
        let mut tx = begin(&pool).await?;
        for i in chunk * 1000..(chunk + 1) * 1000 {
            let vals = json!({
                "Name": format!("Order {i:06}"),
                "Customer": format!("{} {}", word(i, 1), i % 977),
                "Region": regions[i % regions.len()],
                "Note": sentence(i, 4),
                "Quantity": 1 + (i * 7) % 50,
                "Amount": ((i * 37) % 100_000) as f64 / 100.0,
                "Paid": i % 3 == 0,
                "Ordered": format!("2026-{:02}-{:02}", 1 + i % 12, 1 + i % 28),
                "Shipped": format!("2026-{:02}-{:02}T{:02}:00:00Z", 1 + i % 12, 1 + i % 28, i % 24),
                "Stage": stages[i % stages.len()],
            });
            let id: Uuid = sqlx::query_scalar("select row_create($1, $2)")
                .bind(table)
                .bind(vals)
                .fetch_one(&mut *tx)
                .await?;
            // 2 % of the rows: restricted to a single user.
            if i % 50 == 0 {
                sqlx::query("select acl_override($1)")
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("select acl_set_inherits($1, false)")
                    .bind(id)
                    .execute(&mut *tx)
                    .await?;
                sqlx::query("select acl_grant($1, $2, 7)")
                    .bind(id)
                    .bind(people[(i / 50) % users].1)
                    .execute(&mut *tx)
                    .await?;
            } else {
                rows.push(id);
            }
        }
        tx.commit().await?;
        if chunk % 10 == 9 {
            note(&format!("{} rows", (chunk + 1) * 1000));
        }
    }

    // Ten charts on the table and a document that embeds them.
    let mut tx = begin(&pool).await?;
    let c = |name: &str| columns[name];
    let configs = [
        json!({"chart": {"type": "bar", "x": c("Region")}}),
        json!({"chart": {"type": "bar", "x": c("Stage")}}),
        json!({"chart": {"type": "pie", "x": c("Paid")}}),
        json!({"chart": {"type": "bar", "x": c("Region"), "y": {"agg": "sum", "column": c("Amount")}}}),
        json!({"chart": {"type": "line", "x": c("Ordered"), "y": {"agg": "sum", "column": c("Quantity")}}}),
        json!({"chart": {"type": "bar", "x": c("Stage"), "series": c("Region")}}),
        json!({"chart": {"type": "bar", "x": c("Stage"), "y": {"agg": "avg", "column": c("Amount")}}}),
        json!({"chart": {"type": "number", "y": {"agg": "sum", "column": c("Amount")}}}),
        json!({"chart": {"type": "number"}}),
        json!({"chart": {"type": "bar", "x": c("Region"), "y": {"agg": "max", "column": c("Quantity")}},
               "filters": [{"column": c("Paid"), "op": "is", "value": true}]}),
    ];
    assert_eq!(configs.len(), CHARTS);
    let mut charts = Vec::new();
    for (i, config) in configs.iter().enumerate() {
        let id: Uuid = sqlx::query_scalar("select view_create($1, $2, $1, $3, 'chart', $4)")
            .bind(table)
            .bind(format!("Chart {}", i + 1))
            .bind(facet)
            .bind(config)
            .fetch_one(&mut *tx)
            .await?;
        charts.push(id);
    }
    let body_column: i32 = sqlx::query_scalar(
        "select c.id from column_def c join facet_def f on f.id = c.facet_id
         where f.name = 'document' and c.pg_name = 'body'",
    )
    .fetch_one(&mut *tx)
    .await?;
    let dashboard: Uuid = sqlx::query_scalar("select document_create($1, 'Orders dashboard')")
        .bind(spaces[1])
        .fetch_one(&mut *tx)
        .await?;
    let doc = yrs::Doc::new();
    {
        let frag = facets::collab::doc::fragment(&doc);
        let mut txn = doc.transact_mut();
        frag.push_back(
            &mut txn,
            XmlElementPrelim::new(
                "paragraph",
                [XmlTextPrelim::new("Orders at a glance").into()],
            ),
        );
        for id in &charts {
            let el = frag.push_back(&mut txn, XmlElementPrelim::empty("embeddedView"));
            el.insert_attribute(&mut txn, "id", id.to_string());
        }
    }
    sqlx::query("select richtext_save_refs($1, $2, $3, $4, '{}', $5)")
        .bind(dashboard)
        .bind(body_column)
        .bind(facets::collab::doc::encode(&doc))
        .bind(facets::collab::doc::projection(&doc))
        .bind(&charts)
        .execute(&mut *tx)
        .await?;
    tx.commit().await?;
    note("dashboard with ten charts");

    // Documents and tickets, spread over the spaces.
    let mut docs = Vec::with_capacity(DOCUMENTS);
    for chunk in 0..DOCUMENTS / 500 {
        let mut tx = begin(&pool).await?;
        for i in chunk * 500..(chunk + 1) * 500 {
            let id: Uuid = sqlx::query_scalar("select document_create($1, $2, $3)")
                .bind(spaces[i % SPACES])
                .bind(format!("{} {} {i}", word(i, 3), word(i, 5)))
                .bind(sentence(i, 60))
                .fetch_one(&mut *tx)
                .await?;
            docs.push(id);
        }
        tx.commit().await?;
    }
    note(&format!("{DOCUMENTS} documents"));
    let mut tickets = Vec::with_capacity(TICKETS);
    for chunk in 0..TICKETS / 500 {
        let mut tx = begin(&pool).await?;
        for i in chunk * 500..(chunk + 1) * 500 {
            let id: Uuid = sqlx::query_scalar("select ticket_create($1, $2)")
                .bind(spaces[i % SPACES])
                .bind(format!("{} {} {i}", word(i, 11), word(i, 13)))
                .fetch_one(&mut *tx)
                .await?;
            tickets.push(id);
        }
        tx.commit().await?;
    }
    note(&format!("{TICKETS} tickets"));
    pool.close().await;

    let shared_docs = docs.iter().take(SHARED_DOCS).copied().collect();
    Ok(Data {
        password: PASSWORD.into(),
        users: people,
        spaces,
        channels,
        large_channel: large,
        table,
        edit_column: columns["Note"],
        rows: sample(&rows),
        dashboard,
        charts,
        docs: sample(&docs[SHARED_DOCS..]),
        shared_docs,
        tickets: sample(&tickets),
        body_column,
    })
}
