//! Probes of the security review (docs/security-review.md) that are cheap to repeat.
//!
//! Each test states the behaviour that holds since the findings and decisions of
//! docs/security-review-results.md were dealt with (its number is in the comment). The
//! findings about live editing are tested in tests/collab.rs, the one about event streams
//! in tests/events.rs, the database's own rules in sql/99_smoke.sql.

mod common;

use common::*;
use serde_json::json;
use uuid::Uuid;

/// One value read in a transaction acting as `principal`; the error if the statement fails.
async fn scalar_as<T>(
    app: &TestApp,
    principal: Uuid,
    sql: &'static str,
    binds: &[Uuid],
) -> Result<T, sqlx::Error>
where
    T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
{
    let mut tx = facets::db::begin_as(&app.pool, principal).await.unwrap();
    let mut q = sqlx::query_scalar::<_, T>(sql);
    for b in binds {
        q = q.bind(*b);
    }
    let v = q.fetch_one(&mut *tx).await?;
    tx.commit().await.unwrap();
    Ok(v)
}

/// A root space "Team" that does not inherit: olga administers it, walter writes, rita reads.
struct Team {
    space: Uuid,
    olga: Uuid,
    walter: Uuid,
    rita: Uuid,
}

async fn team(app: &TestApp) -> Team {
    let olga = app.create_user("olga", "olga-password-1").await;
    let walter = app.create_user("walter", "walter-password-1").await;
    let rita = app.create_user("rita", "rita-password-1").await;
    let space: Uuid = app.as_master("select space_create('Team')", &[]).await;
    app.restrict(facets::auth::SYSTEM, space).await;
    app.exec_as(
        facets::auth::SYSTEM,
        &[
            ("select acl_grant($1, $2, 15)", &[space, olga]),
            ("select acl_grant($1, $2, 7)", &[space, walter]),
            ("select acl_grant($1, $2, 1)", &[space, rita]),
        ],
    )
    .await;
    Team {
        space,
        olga,
        walter,
        rita,
    }
}

// ---- Section 1: database -----------------------------------------------------------------

/// Check 1.9: a transaction that never said who the user is reads nothing.
#[tokio::test]
async fn without_a_principal_nothing_is_readable() {
    let app = TestApp::start().await;
    let t = team(&app).await;
    app.exec_as(
        t.olga,
        &[("select document_create($1, 'Page', '')", &[t.space])],
    )
    .await;
    let mut tx = app.pool.begin().await.unwrap();
    for table in ["object", "document", "space", "principal", "op", "edge"] {
        let n: i64 =
            sqlx::query_scalar(sqlx::AssertSqlSafe(format!("select count(*) from {table}")))
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        assert_eq!(n, 0, "{table} is readable without a principal");
    }
    let made = sqlx::query("select document_create($1, 'x', '')")
        .bind(t.space)
        .execute(&mut *tx)
        .await;
    assert!(made.is_err(), "a document was created without a principal");
}

/// Check 1.12, the plain case: a creator who loses write loses the admin right too.
#[tokio::test]
async fn a_creator_who_loses_write_loses_admin() {
    let app = TestApp::start().await;
    let t = team(&app).await;
    let doc: Uuid = scalar_as(
        &app,
        t.walter,
        "select document_create($1, 'Walters page', '')",
        &[t.space],
    )
    .await
    .unwrap();
    let before: bool = scalar_as(&app, t.walter, "select can($1, 8)", &[doc])
        .await
        .unwrap();
    assert!(before, "the creator administers their page");
    app.exec_as(
        facets::auth::SYSTEM,
        &[("select acl_grant($1, $2, 1)", &[t.space, t.walter])],
    )
    .await;
    let after: bool = scalar_as(&app, t.walter, "select can($1, 8)", &[doc])
        .await
        .unwrap();
    assert!(!after, "a creator without write still administers the page");
}

/// Finding 1.15 a: a writer moves an administrator's page into a space only the writer sees.
#[tokio::test]
async fn a_writer_cannot_take_a_page_away_by_moving_it() {
    let app = TestApp::start().await;
    let t = team(&app).await;
    let doc: Uuid = scalar_as(
        &app,
        t.olga,
        "select document_create($1, 'Olgas page', '')",
        &[t.space],
    )
    .await
    .unwrap();
    let hideout: Uuid = scalar_as(
        &app,
        t.walter,
        "select space_create('hideout', $1)",
        &[t.space],
    )
    .await
    .unwrap();
    app.restrict(t.walter, hideout).await;
    // Whether the move is refused or allowed is the fix's choice; the administrator of the
    // space must not lose the page either way.
    let _ = scalar_as::<Option<bool>>(
        &app,
        t.walter,
        "select object_move($1, $2) is null",
        &[doc, hideout],
    )
    .await;
    let rights: i32 = scalar_as(&app, t.olga, "select my_rights($1)", &[doc])
        .await
        .unwrap();
    assert!(
        rights >= 8,
        "the space administrator lost the page (rights {rights})"
    );
}

/// Finding 1.15 a, the other direction: moving a page out of a restricted space widens who
/// may read it, with only the write right.
#[tokio::test]
async fn a_writer_cannot_publish_a_page_by_moving_it() {
    let app = TestApp::start().await;
    let t = team(&app).await;
    let home = home(&app).await;
    let outsider = app.create_user("otto", "otto-password-1").await;
    let doc: Uuid = scalar_as(
        &app,
        t.olga,
        "select document_create($1, 'Internal', '')",
        &[t.space],
    )
    .await
    .unwrap();
    let _ = scalar_as::<Option<bool>>(
        &app,
        t.walter,
        "select object_move($1, $2) is null",
        &[doc, home],
    )
    .await;
    let rights: i32 = scalar_as(&app, outsider, "select my_rights($1)", &[doc])
        .await
        .unwrap();
    assert_eq!(rights, 0, "someone outside the space reads the moved page");
}

/// Finding 1.15 b: any signed-in user trashes Home, with pages they cannot read.
#[tokio::test]
async fn an_ordinary_user_cannot_delete_a_built_in_space_in_the_database() {
    let app = TestApp::start().await;
    let t = team(&app).await;
    let home = home(&app).await;
    let _ =
        scalar_as::<Option<bool>>(&app, t.rita, "select object_delete($1) is null", &[home]).await;
    let live: bool = app
        .as_master(
            "select deleted_at is null from object where id = (select object_id from core_ref where name = 'home')",
            &[],
        )
        .await;
    assert!(
        live,
        "an ordinary user deleted Home through the SQL function"
    );
}

/// Finding 1.17: the log gives a reader the grants that `acl_list` refuses them.
#[tokio::test]
async fn a_reader_does_not_read_the_rights_history() {
    let app = TestApp::start().await;
    let t = team(&app).await;
    let listed = scalar_as::<i64>(
        &app,
        t.rita,
        "select count(*) from acl_list($1)",
        &[t.space],
    )
    .await;
    assert!(listed.is_err(), "a reader may list the rights");
    let logged: i64 = scalar_as(
        &app,
        t.rita,
        "select count(*) from op where object_id = $1 and kind = 'acl'",
        &[t.space],
    )
    .await
    .unwrap();
    assert_eq!(
        logged, 0,
        "a reader reads {logged} rights changes in the log"
    );
}

/// Finding 3.10: a slow statement must not hold a pooled connection for ever.
#[tokio::test]
async fn the_application_role_has_a_statement_timeout() {
    let app = TestApp::start().await;
    let mut c = app.pool.acquire().await.unwrap();
    let v: String = sqlx::query_scalar("show statement_timeout")
        .fetch_one(&mut *c)
        .await
        .unwrap();
    assert_ne!(v, "0", "statement_timeout is off for the application role");
}

// ---- Section 2: login and sessions -------------------------------------------------------

/// Finding 2.4: a password set by the master must end the sessions opened with the old one.
#[tokio::test]
async fn a_password_reset_by_the_master_ends_the_users_sessions() {
    let app = TestApp::start().await;
    let id = app.create_user("lena", "lena-password-1").await;
    let lena = app.login("lena", "lena-password-1").await;
    let master = app.master().await;
    assert_eq!(get_text(&app, &lena, "/account").await.0, 200);
    let r = master
        .post(app.url("/ui/admin/users/password"))
        .form(&[
            ("user", id.to_string()),
            ("password", "a-new-password-1".to_string()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let (status, _) = get_text(&app, &lena, "/account").await;
    assert_ne!(status, 200, "the session from before the reset still works");
}

/// Finding 2.6: a header the client chooses must not give it a fresh login limit.
#[tokio::test]
async fn a_forged_forwarded_address_does_not_reset_the_login_limit() {
    let app = TestApp::start().await;
    app.create_user("nora", "nora-password-1").await;
    let c = app.client();
    let mut last = 0;
    for i in 0..8 {
        let r = c
            .post(app.url("/login"))
            .header("x-forwarded-for", format!("203.0.113.{i}"))
            .form(&[
                ("username", "nora"),
                ("password", "wrong-password"),
                ("next", "/"),
            ])
            .send()
            .await
            .unwrap();
        last = r.status().as_u16();
    }
    assert_eq!(last, 429, "eight wrong passwords and still no limit");
}

// ---- Sections 4 and 5: content and queries -----------------------------------------------

/// Finding 4.7: the title of a restricted page, mentioned by someone who may read it, must
/// not reach other readers of the message through search.
#[tokio::test]
async fn a_restricted_title_does_not_leak_through_a_message_that_mentions_it() {
    let app = TestApp::start().await;
    let olga_id = app.create_user("olga", "olga-password-1").await;
    app.create_user("rita", "rita-password-1").await;
    let olga = app.login("olga", "olga-password-1").await;
    let rita = app.login("rita", "rita-password-1").await;
    let home = home(&app).await;

    let doc = create_node(&app, &olga, home, "document").await;
    rename(&app, &olga, doc, "Zebrafinch acquisition").await;
    app.restrict(olga_id, doc).await;
    assert_eq!(get_text(&app, &rita, &format!("/d/{doc}")).await.0, 404);

    let channel = create_node(&app, &olga, home, "channel").await;
    let content = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": "please read "},
        {"type": "mention", "attrs": {"id": doc}},
    ]}]});
    let r = olga
        .post(app.url(&format!("/ui/messages/{channel}")))
        .json(&json!({ "content": content }))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "post: {}", r.status());

    // The query is echoed in the search field, so look for the other word of the title.
    for path in [
        "/search?q=Zebrafinch",
        "/ui/palette?q=Zebrafinch",
        "/search?q=please",
    ] {
        let (status, html) = get_text(&app, &rita, path).await;
        assert_eq!(status, 200, "{path}");
        assert!(
            !html.contains("acquisition"),
            "{path} shows the restricted title to someone who cannot read the page"
        );
    }
}

/// Finding 5.4: the grid takes any number of filters; a saved view takes 50.
#[tokio::test]
async fn the_grid_refuses_more_filters_than_a_view_may_have() {
    let app = TestApp::start().await;
    app.create_user("olga", "olga-password-1").await;
    let olga = app.login("olga", "olga-password-1").await;
    let home = home(&app).await;
    let table = create_node(&app, &olga, home, "datatable").await;
    let (status, schema) = api_get(&app, &olga, &format!("/api/tables/{table}/schema")).await;
    assert_eq!(status, 200);
    let col = schema["columns"][0]["id"].clone();
    let filters = serde_json::Value::Array(vec![
        json!({"col": col, "op": "contains", "value": "x"});
        500
    ]);
    let r = olga
        .get(app.url(&format!("/api/tables/{table}/rows")))
        .query(&[("filters", filters.to_string())])
        .send()
        .await
        .unwrap();
    let status = r.status();
    let body = r.text().await.unwrap();
    assert!(
        status.is_client_error() && body.contains("filter"),
        "500 filters were not refused as too many: {status} {}",
        &body[..body.len().min(120)]
    );
}

// ---- Added with the fixes ----------------------------------------------------------------

/// Signs in and returns the session cookie header value.
async fn cookie(app: &TestApp, name: &str, password: &str) -> String {
    let c = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap();
    let r = c
        .post(app.url("/login"))
        .header("origin", app.url(""))
        .form(&[("username", name), ("password", password), ("next", "/")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 303);
    let set = r.headers()["set-cookie"].to_str().unwrap();
    set.split(';').next().unwrap().to_string()
}

/// Finding 2.4, the other way in: `facets set-password` ends the user's sessions too.
#[tokio::test]
async fn a_password_set_from_the_command_line_ends_the_users_sessions() {
    let app = TestApp::start().await;
    app.create_user("lena", "lena-password-1").await;
    let lena = app.login("lena", "lena-password-1").await;
    assert_eq!(get_text(&app, &lena, "/account").await.0, 200);
    let hash = facets::auth::password::hash("another-password-1").unwrap();
    facets::auth::set_password_as_master(&app.pool, "lena", &hash)
        .await
        .unwrap();
    assert_ne!(get_text(&app, &lena, "/account").await.0, 200);
    let again = app.login("lena", "another-password-1").await;
    assert_eq!(get_text(&app, &again, "/account").await.0, 200);
}

/// Finding 2.6, first part: wrong passwords sent at the same moment cannot all be tried.
#[tokio::test]
async fn parallel_wrong_passwords_do_not_outrun_the_login_limit() {
    let app = TestApp::start().await;
    app.create_user("nora", "nora-password-1").await;
    let c = app.client();
    let attempts = (0..30).map(|_| {
        let c = c.clone();
        let url = app.url("/login");
        async move {
            c.post(url)
                .form(&[
                    ("username", "nora"),
                    ("password", "wrong-password"),
                    ("next", "/"),
                ])
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    });
    let answers = futures::future::join_all(attempts).await;
    let tried = answers.iter().filter(|s| **s != 429).count();
    assert_eq!(tried, 5, "{answers:?}");
    // The right password is refused too while the limit holds, and nothing was hashed for it.
    let r = c
        .post(app.url("/login"))
        .form(&[
            ("username", "nora"),
            ("password", "nora-password-1"),
            ("next", "/"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 429);
}

/// Finding 3.9: a name longer than any principal's is refused before it is remembered.
#[tokio::test]
async fn an_overlong_username_is_refused_and_not_counted() {
    let app = TestApp::start().await;
    let c = app.client();
    let long = "x".repeat(100_000);
    for _ in 0..8 {
        let r = c
            .post(app.url("/login"))
            .form(&[
                ("username", long.as_str()),
                ("password", "whatever-1"),
                ("next", "/"),
            ])
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 401, "never 429: the name is not kept");
        let body = r.text().await.unwrap();
        assert!(!body.contains("xxxxxxxxxx"), "the name is not echoed");
    }
}

/// Decision D14: guesses of the current password are limited like logins.
#[tokio::test]
async fn guesses_of_the_current_password_are_limited() {
    let app = TestApp::start().await;
    app.create_user("mira", "mira-password-1").await;
    let mira = app.login("mira", "mira-password-1").await;
    let guess = |current: &'static str| {
        let mira = mira.clone();
        let url = app.url("/account/password");
        async move {
            mira.post(url)
                .form(&[
                    ("current", current),
                    ("new", "a-new-password-1"),
                    ("confirm", "a-new-password-1"),
                ])
                .send()
                .await
                .unwrap()
                .status()
                .as_u16()
        }
    };
    let mut answers = Vec::new();
    for _ in 0..6 {
        answers.push(guess("not-the-password").await);
    }
    assert!(answers[..5].iter().all(|s| *s != 429), "{answers:?}");
    assert_eq!(answers[5], 429, "{answers:?}");
    // Also the right one waits now, and so does a login from this address: it is one
    // count. The session itself goes on.
    assert_eq!(guess("mira-password-1").await, 429);
    let r = app
        .client()
        .post(app.url("/login"))
        .form(&[
            ("username", "mira"),
            ("password", "mira-password-1"),
            ("next", "/"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 429);
    assert_eq!(get_text(&app, &mira, "/account").await.0, 200);
}

/// Finding 5.10: a request holds no database connection while its body has not arrived.
#[tokio::test]
async fn idle_request_bodies_do_not_take_the_database_connections() {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let app = TestApp::start().await;
    app.create_user("olga", "olga-password-1").await;
    let olga = app.login("olga", "olga-password-1").await;
    let session = cookie(&app, "olga", "olga-password-1").await;
    let addr = app.url("").trim_start_matches("http://").to_string();
    // More than the pool has connections: headers of a POST, and then nothing.
    let mut idle = Vec::new();
    for _ in 0..20 {
        let mut s = tokio::net::TcpStream::connect(&addr).await.unwrap();
        let head = format!(
            "POST /ui/tags HTTP/1.1\r\nHost: {addr}\r\nOrigin: http://{addr}\r\nCookie: {session}\r\n\
             Content-Type: application/json\r\nContent-Length: 64\r\n\r\n"
        );
        s.write_all(head.as_bytes()).await.unwrap();
        idle.push(s);
    }
    tokio::time::sleep(std::time::Duration::from_millis(500)).await;
    for path in ["/account", "/healthz", "/account"] {
        let answer = tokio::time::timeout(
            std::time::Duration::from_secs(3),
            get_text(&app, &olga, path),
        )
        .await;
        assert_eq!(
            answer.map(|a| a.0.as_u16()).ok(),
            Some(200),
            "{path} waits for a connection"
        );
    }
    // The idle requests are answered when their time is up.
    let mut first = idle.remove(0);
    let mut buf = vec![0u8; 64];
    let n = tokio::time::timeout(std::time::Duration::from_secs(14), first.read(&mut buf))
        .await
        .expect("no answer to a request whose body never came")
        .unwrap();
    let head = String::from_utf8_lossy(&buf[..n]).to_string();
    assert!(head.starts_with("HTTP/1.1 408"), "{head}");
}

/// Decision D10: an upload stops at the first field that is not the file.
#[tokio::test]
async fn an_upload_with_another_field_is_refused_before_it_is_read() {
    use reqwest::multipart::{Form, Part};
    let app = TestApp::start().await;
    app.create_user("olga", "olga-password-1").await;
    let olga = app.login("olga", "olga-password-1").await;
    let home = home(&app).await;
    let doc = create_node(&app, &olga, home, "document").await;
    let file = || {
        Part::bytes(b"hello".to_vec())
            .file_name("a.txt")
            .mime_str("text/plain")
            .unwrap()
    };
    let r = olga
        .post(app.url(&format!("/ui/files/{doc}")))
        .multipart(
            Form::new()
                .text("padding", "x".repeat(200_000))
                .part("file", file()),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 400);
    let r = olga
        .post(app.url(&format!("/ui/files/{doc}")))
        .multipart(Form::new().part("file", file()))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.status());
}

/// Finding 3.7: what cannot be seen answers like what does not exist, on the five routes
/// that said "forbidden" before.
#[tokio::test]
async fn requests_that_name_an_unreadable_object_answer_not_found() {
    let app = TestApp::start().await;
    let olga_id = app.create_user("olga", "olga-password-1").await;
    app.create_user("rita", "rita-password-1").await;
    let olga = app.login("olga", "olga-password-1").await;
    let rita = app.login("rita", "rita-password-1").await;
    let home = home(&app).await;
    let secret = create_node(&app, &olga, home, "space").await;
    app.restrict(olga_id, secret).await;
    let unknown = Uuid::from_u128(0x018f3b1c_7a3e_7c11_9a55_0123456789ab);
    let template: Uuid = app
        .as_master(
            "select object_id from template order by builtin limit 1",
            &[],
        )
        .await;
    // A message Rita can read, and one she cannot.
    let channel = create_node(&app, &olga, home, "channel").await;
    let hidden_channel = create_node(&app, &olga, secret, "channel").await;
    let mut messages = Vec::new();
    for c in [channel, hidden_channel] {
        let content = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
            {"type": "text", "text": "make something of this"}]}]});
        let r = olga
            .post(app.url(&format!("/ui/messages/{c}")))
            .json(&json!({ "content": content }))
            .send()
            .await
            .unwrap();
        assert!(r.status().is_success());
        let id: Uuid = scalar_as(
            &app,
            olga_id,
            "select o.id from object o where o.container_id = $1 order by o.id desc limit 1",
            &[c],
        )
        .await
        .unwrap();
        messages.push(id);
    }
    let (message, hidden_message) = (messages[0], messages[1]);

    for place in [secret, unknown] {
        let r = rita
            .post(app.url("/ui/tags"))
            .json(&json!({"space": place, "name": "probe"}))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404, "tag in {place}");
        let r = rita
            .post(app.url(&format!("/ui/space-workflows/{place}")))
            .form(&[("facet", "1"), ("workflow", "")])
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404, "workflow of {place}");
        let r = rita
            .post(app.url(&format!("/ui/templates/{template}/use")))
            .form(&[("container", place.to_string())])
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404, "template into {place}");
        let r = rita
            .post(app.url(&format!("/ui/derive/{message}")))
            .form(&[
                ("to", "document".to_string()),
                ("container", place.to_string()),
            ])
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404, "derive into {place}");
    }
    for source in [hidden_message, unknown] {
        let r = rita
            .post(app.url(&format!("/ui/derive/{source}")))
            .form(&[
                ("to", "document".to_string()),
                ("container", home.to_string()),
            ])
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 404, "derive from {source}");
    }
    // What she may do still works.
    let r = rita
        .post(app.url(&format!("/ui/derive/{message}")))
        .form(&[
            ("to", "document".to_string()),
            ("container", home.to_string()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
}

/// Decision D4: a copy does not take access lists along, and says so before it is made.
#[tokio::test]
async fn copying_something_restricted_warns_first() {
    let app = TestApp::start().await;
    let olga_id = app.create_user("olga", "olga-password-1").await;
    let olga = app.login("olga", "olga-password-1").await;
    let home = home(&app).await;
    let open = create_node(&app, &olga, home, "document").await;
    let parent = create_node(&app, &olga, home, "document").await;
    let child = create_node(&app, &olga, parent, "document").await;
    app.restrict(olga_id, child).await;

    // Nothing restricted: copied at once, and the template dialog has no warning.
    let r = olga
        .post(app.url(&format!("/ui/nodes/{open}/duplicate")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    let (_, dialog) = get_text(&app, &olga, &format!("/ui/templates/save/{open}")).await;
    assert!(!dialog.contains("dialog__warning"));

    // Restricted itself, or something inside: first the question, then the copy.
    for id in [child, parent] {
        let r = olga
            .post(app.url(&format!("/ui/nodes/{id}/duplicate")))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 200);
        assert_eq!(r.headers()["hx-retarget"], "#dialog-root");
        let body = r.text().await.unwrap();
        assert!(
            body.contains("dialog__warning") && body.contains("duplicate?confirm=true"),
            "{body}"
        );
        let (_, dialog) = get_text(&app, &olga, &format!("/ui/templates/save/{id}")).await;
        assert!(dialog.contains("dialog__warning"), "{dialog}");
        let r = olga
            .post(app.url(&format!("/ui/nodes/{id}/duplicate?confirm=true")))
            .send()
            .await
            .unwrap();
        assert_eq!(r.status(), 201);
    }
}
