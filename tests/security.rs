//! Probes of the security review (docs/security-review.md) that are cheap to repeat.
//!
//! A test marked `#[ignore]` reproduces a finding of docs/security-review-results.md that
//! is not fixed yet: it states the behaviour that should hold and fails today. Remove the
//! attribute together with the fix. Run them with `cargo test --test security -- --ignored`.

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
#[ignore = "finding 1.15 a: not fixed"]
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
#[ignore = "finding 1.15 a: not fixed"]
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
#[ignore = "finding 1.15 b: not fixed"]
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
#[ignore = "finding 1.17: not fixed"]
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
#[ignore = "finding 3.10: not fixed"]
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
#[ignore = "finding 2.4: not fixed"]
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
#[ignore = "finding 2.6: not fixed"]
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
#[ignore = "finding 4.7: not fixed"]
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
#[ignore = "finding 5.4: not fixed"]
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
