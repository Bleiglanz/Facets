//! Test harness: a fresh database per test (roles as in section 5, migrations applied) and
//! the server on a free port.
#![allow(dead_code)]

use facets::server::AppState;
use facets::{Config, db, migrate};
use sqlx::postgres::PgConnectOptions;
use sqlx::{ConnectOptions, Connection, PgConnection, PgPool};
use std::str::FromStr;
use std::sync::Once;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

pub const OWNER_PW: &str = "facets_owner_dev";
pub const APP_PW: &str = "facets_app_dev";

pub fn admin_url() -> String {
    std::env::var("TEST_ADMIN_URL")
        .unwrap_or_else(|_| "postgres://postgres@127.0.0.1:5455/postgres".into())
}

pub struct TestDb {
    pub name: String,
    pub app_url: String,
    pub owner_url: String,
}

fn url_for(admin: &PgConnectOptions, user: &str, pw: &str, db: &str) -> String {
    format!(
        "postgres://{user}:{pw}@{}:{}/{db}",
        admin.get_host(),
        admin.get_port()
    )
}

static WARN_ONCE: Once = Once::new();

pub async fn fresh_db() -> TestDb {
    let admin_opts = PgConnectOptions::from_str(&admin_url()).expect("TEST_ADMIN_URL");
    let mut admin = admin_opts.connect().await.expect("connect TEST_ADMIN_URL");

    // Roles are cluster-wide: create them once, serialised across parallel tests.
    sqlx::query("select pg_advisory_lock(424242)")
        .execute(&mut admin)
        .await
        .unwrap();
    let have: bool =
        sqlx::query_scalar("select exists (select 1 from pg_roles where rolname = 'facets_owner')")
            .fetch_one(&mut admin)
            .await
            .unwrap();
    if !have {
        for stmt in [
            "do $$ begin if not exists (select from pg_roles where rolname = 'app_user') then create role app_user nologin; end if; end $$".to_string(),
            format!("create role facets_owner login password '{OWNER_PW}'"),
            format!("create role facets_app login password '{APP_PW}' in role app_user"),
            "grant app_user to facets_owner".to_string(),
        ] {
            sqlx::raw_sql(sqlx::AssertSqlSafe(stmt)).execute(&mut admin).await.unwrap();
        }
    }
    // The safety nets of deploy/init-db.sh.
    for stmt in [
        "alter role facets_app set idle_in_transaction_session_timeout = '15s'",
        "alter role facets_app set lock_timeout = '5s'",
        "alter role facets_app set statement_timeout = '10s'",
    ] {
        sqlx::raw_sql(stmt).execute(&mut admin).await.unwrap();
    }
    drop_stale(&mut admin).await;
    sqlx::query("select pg_advisory_unlock(424242)")
        .execute(&mut admin)
        .await
        .unwrap();

    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let name = format!(
        "facets_t_{ts}_{}",
        &uuid::Uuid::new_v4().simple().to_string()[..10]
    );
    for stmt in [
        format!("create database {name} owner facets_owner"),
        format!("alter role facets_owner in database {name} set search_path = facets"),
        format!("alter role facets_app in database {name} set search_path = facets"),
    ] {
        sqlx::raw_sql(sqlx::AssertSqlSafe(stmt))
            .execute(&mut admin)
            .await
            .unwrap();
    }
    admin.close().await.ok();

    let owner_url = url_for(&admin_opts, "facets_owner", OWNER_PW, &name);
    let app_url = url_for(&admin_opts, "facets_app", APP_PW, &name);
    let mut owner = PgConnection::connect(&owner_url)
        .await
        .expect("connect as owner");
    sqlx::raw_sql("create schema facets authorization facets_owner")
        .execute(&mut owner)
        .await
        .unwrap();
    let v: String = sqlx::query_scalar("select current_setting('server_version_num')")
        .fetch_one(&mut owner)
        .await
        .unwrap();
    if v.parse::<i64>().unwrap() < 180000 {
        WARN_ONCE.call_once(|| {
            eprintln!("WARNING: test database server is older than PostgreSQL 18; installing scripts/pg-shim-uuidv7.sql for tests only");
        });
        let shim = std::fs::read_to_string(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/scripts/pg-shim-uuidv7.sql"
        ))
        .unwrap();
        sqlx::raw_sql(sqlx::AssertSqlSafe(shim))
            .execute(&mut owner)
            .await
            .unwrap();
    }
    owner.close().await.ok();
    migrate_for_tests(&owner_url).await;
    TestDb {
        name,
        app_url,
        owner_url,
    }
}

async fn migrate_for_tests(owner_url: &str) {
    migrate::run_unchecked_version(owner_url)
        .await
        .expect("migrations");
}

/// Drops test databases left behind by earlier runs (older than two hours).
async fn drop_stale(admin: &mut PgConnection) {
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let names: Vec<String> =
        sqlx::query_scalar("select datname from pg_database where datname like 'facets\\_t\\_%'")
            .fetch_all(&mut *admin)
            .await
            .unwrap_or_default();
    for n in names {
        let ts = n
            .split('_')
            .nth(2)
            .and_then(|t| t.parse::<u64>().ok())
            .unwrap_or(0);
        if ts + 7200 < now {
            let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
                "drop database if exists {n} with (force)"
            )))
            .execute(&mut *admin)
            .await;
        }
    }
}

pub async fn drop_db(name: &str) {
    if let Ok(mut admin) = PgConnection::connect(&admin_url()).await {
        let _ = sqlx::raw_sql(sqlx::AssertSqlSafe(format!(
            "drop database if exists {name} with (force)"
        )))
        .execute(&mut admin)
        .await;
    }
}

pub struct TestApp {
    pub base: String,
    pub db: TestDb,
    pub pool: PgPool,
    pub state: AppState,
    handle: tokio::task::JoinHandle<()>,
}

impl TestApp {
    pub async fn start() -> TestApp {
        let db = fresh_db().await;
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let base = format!("http://127.0.0.1:{}", addr.port());
        let cfg = Config {
            database_url: db.app_url.clone(),
            migrate_url_set: false,
            trust_forwarded_for: false,
            bind_addr: addr,
            public_url: base.clone(),
            session_ttl_days: 14,
            log_json: false,
            db_max_connections: 8,
            // A directory of its own per test database, and a small limit to test against.
            files_dir: std::env::temp_dir().join(format!("facets-test-files-{}", db.name)),
            max_upload_bytes: 256 * 1024,
        };
        let pool = db::connect(&cfg.database_url, cfg.db_max_connections)
            .await
            .unwrap();
        let state = AppState::new(pool.clone(), cfg);
        state.start_background().await.unwrap();
        let st = state.clone();
        let handle = tokio::spawn(async move {
            facets::server::run(st, listener).await.unwrap();
        });
        TestApp {
            base,
            db,
            pool,
            state,
            handle,
        }
    }

    pub fn url(&self, path: &str) -> String {
        format!("{}{}", self.base, path)
    }

    /// Stops the server, saves collaborative state and drops the database.
    pub async fn stop(self) {
        self.state.shutdown.trigger();
        let _ = tokio::time::timeout(Duration::from_secs(5), self.handle).await;
        facets::server::finish(&self.state).await;
        self.pool.close().await;
        // The uploads of this test live in a directory named after its database.
        let files = &self.state.cfg.files_dir;
        if files.starts_with(std::env::temp_dir())
            && files.ends_with(format!("facets-test-files-{}", self.db.name))
        {
            let _ = std::fs::remove_dir_all(files);
        }
        drop_db(&self.db.name).await;
    }
}

pub const MASTER_PW: &str = "master-password-123";

impl TestApp {
    /// A client that keeps cookies, does not follow redirects and sends the app's Origin
    /// (as a browser does on same-origin POSTs).
    pub fn client(&self) -> reqwest::Client {
        let mut h = reqwest::header::HeaderMap::new();
        h.insert("origin", self.base.parse().unwrap());
        reqwest::Client::builder()
            .cookie_store(true)
            .redirect(reqwest::redirect::Policy::none())
            .default_headers(h)
            .build()
            .unwrap()
    }

    /// Runs `f` in a transaction acting as the master.
    pub async fn as_master<T>(&self, sql: &str, binds: &[&str]) -> T
    where
        T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
    {
        let mut tx = facets::db::begin_as(&self.pool, facets::auth::SYSTEM)
            .await
            .unwrap();
        let mut q = sqlx::query_scalar::<_, T>(sqlx::AssertSqlSafe(sql.to_string()));
        for b in binds {
            q = q.bind(b.to_string());
        }
        let v = q.fetch_one(&mut *tx).await.unwrap();
        tx.commit().await.unwrap();
        v
    }

    /// Creates a user with a password (as the master) and returns its id.
    pub async fn create_user(&self, name: &str, password: &str) -> uuid::Uuid {
        let hash = facets::auth::password::hash(password).unwrap();
        let mut tx = facets::db::begin_as(&self.pool, facets::auth::SYSTEM)
            .await
            .unwrap();
        let id: uuid::Uuid = sqlx::query_scalar("select principal_create('user', $1)")
            .bind(name)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        sqlx::query("select auth_set_password($1, $2)")
            .bind(id)
            .bind(hash)
            .execute(&mut *tx)
            .await
            .unwrap();
        tx.commit().await.unwrap();
        id
    }

    pub async fn set_master_password(&self) {
        let hash = facets::auth::password::hash(MASTER_PW).unwrap();
        facets::auth::set_password_as_master(&self.pool, "system", &hash)
            .await
            .unwrap();
    }

    /// A signed-in client.
    pub async fn login(&self, name: &str, password: &str) -> reqwest::Client {
        let c = self.client();
        let res = c
            .post(self.url("/login"))
            .form(&[("username", name), ("password", password), ("next", "/")])
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 303, "login as {name} failed");
        c
    }

    /// A client signed in as the master. The password is set the first time only:
    /// setting a password ends the sessions of its user, also the master's earlier ones.
    pub async fn master(&self) -> reqwest::Client {
        let known: bool = self
            .as_master("select exists (select 1 from auth_lookup('system'))", &[])
            .await;
        if !known {
            self.set_master_password().await;
        }
        self.login("system", MASTER_PW).await
    }

    /// A connection as the owner role (bypasses RLS), for test setup and inspection.
    pub async fn owner(&self) -> PgConnection {
        PgConnection::connect(&self.db.owner_url).await.unwrap()
    }
}

pub fn location(res: &reqwest::Response) -> String {
    res.headers()
        .get("location")
        .map(|v| v.to_str().unwrap().to_string())
        .unwrap_or_default()
}

/// The Home space id.
pub async fn home(app: &TestApp) -> uuid::Uuid {
    app.as_master::<uuid::Uuid>("select object_id from core_ref where name = 'home'", &[])
        .await
}

/// Creates a node through the UI endpoint and returns its id.
pub async fn create_node(
    app: &TestApp,
    c: &reqwest::Client,
    container: uuid::Uuid,
    facet: &str,
) -> uuid::Uuid {
    let r = c
        .post(app.url("/ui/nodes"))
        .form(&[
            ("container", container.to_string()),
            ("facet", facet.to_string()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200, "create {facet}");
    assert!(r.headers().get("hx-redirect").is_some());
    let v: serde_json::Value = r.json().await.unwrap();
    v["id"].as_str().unwrap().parse().unwrap()
}

pub async fn rename(
    app: &TestApp,
    c: &reqwest::Client,
    id: uuid::Uuid,
    title: &str,
) -> reqwest::StatusCode {
    c.post(app.url(&format!("/ui/nodes/{id}/rename")))
        .form(&[("title", title)])
        .send()
        .await
        .unwrap()
        .status()
}

pub async fn get_text(
    app: &TestApp,
    c: &reqwest::Client,
    path: &str,
) -> (reqwest::StatusCode, String) {
    let r = c.get(app.url(path)).send().await.unwrap();
    (r.status(), r.text().await.unwrap())
}

impl TestApp {
    /// Runs statements in one transaction acting as `principal`; each statement gets `binds`.
    pub async fn exec_as(&self, principal: uuid::Uuid, statements: &[(&str, &[uuid::Uuid])]) {
        let mut tx = facets::db::begin_as(&self.pool, principal).await.unwrap();
        for (sql, binds) in statements {
            let mut q = sqlx::query(sqlx::AssertSqlSafe(sql.to_string()));
            for b in *binds {
                q = q.bind(*b);
            }
            q.execute(&mut *tx).await.unwrap();
        }
        tx.commit().await.unwrap();
    }

    /// Makes `obj` private to `owner` (who must be allowed to change its access).
    pub async fn restrict(&self, owner: uuid::Uuid, obj: uuid::Uuid) {
        self.exec_as(
            owner,
            &[
                ("select acl_override($1)", &[obj]),
                ("select acl_set_inherits($1, false)", &[obj]),
            ],
        )
        .await;
    }
}

/// JSON helpers for the API.
pub async fn api_get(
    app: &TestApp,
    c: &reqwest::Client,
    path: &str,
) -> (reqwest::StatusCode, serde_json::Value) {
    let r = c.get(app.url(path)).send().await.unwrap();
    let s = r.status();
    (s, r.json().await.unwrap_or(serde_json::Value::Null))
}

pub async fn api_send(
    app: &TestApp,
    c: &reqwest::Client,
    method: reqwest::Method,
    path: &str,
    body: serde_json::Value,
) -> (reqwest::StatusCode, serde_json::Value) {
    let r = c
        .request(method, app.url(path))
        .json(&body)
        .send()
        .await
        .unwrap();
    let s = r.status();
    let text = r.text().await.unwrap();
    (
        s,
        serde_json::from_str(&text).unwrap_or(serde_json::Value::String(text)),
    )
}
