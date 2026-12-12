//! Section 14: nodes (create, rename, move with cycle check, delete, restore), the tree,
//! the trash, workflow transitions and isolation of restricted pages.
mod common;

use common::*;
use uuid::Uuid;

#[tokio::test]
async fn create_rename_move_delete_restore() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let c = app.login("ada", "ada-password-1").await;
    let home = home(&app).await;

    // Create a space, a document inside it and a table.
    let space = create_node(&app, &c, home, "space").await;
    let doc = create_node(&app, &c, space, "document").await;
    let table = create_node(&app, &c, home, "datatable").await;
    let (s, body) = get_text(&app, &c, &format!("/s/{space}")).await;
    assert_eq!(s, 200);
    assert!(body.contains("Untitled"));
    let (s, _) = get_text(&app, &c, &format!("/d/{doc}")).await;
    assert_eq!(s, 200);

    // Rename.
    assert_eq!(rename(&app, &c, space, "Projects").await, 200);
    assert_eq!(rename(&app, &c, doc, "Roadmap").await, 200);
    assert_eq!(rename(&app, &c, table, "Tasks").await, 200);
    let (_, tree) = get_text(&app, &c, &format!("/ui/tree/root?current={doc}")).await;
    assert!(
        tree.contains("Projects") && tree.contains("Roadmap") && tree.contains("Tasks"),
        "{tree}"
    );
    let (_, children) = get_text(&app, &c, &format!("/ui/tree/{space}?depth=1")).await;
    assert!(children.contains("Roadmap"));
    assert!(!children.contains("Tasks"));

    // The table has its primary column.
    let mut o = app.owner().await;
    let cols: i64 = sqlx::query_scalar(
        "select count(*) from column_def c join datatable d on d.row_facet = c.facet_id
         where d.object_id = $1 and c.kind = 'text' and c.name = 'Name'",
    )
    .bind(table)
    .fetch_one(&mut o)
    .await
    .unwrap();
    assert_eq!(cols, 1);

    // Move: a cycle is refused with 422, a valid move works.
    let inner = create_node(&app, &c, space, "space").await;
    let r = c
        .post(app.url(&format!("/ui/nodes/{space}/move")))
        .form(&[("container", inner.to_string())])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 422);
    assert!(r.text().await.unwrap().to_lowercase().contains("cycle"));
    let r = c
        .post(app.url(&format!("/ui/nodes/{doc}/move")))
        .form(&[("container", inner.to_string())])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 204);
    assert!(
        r.headers()
            .get("hx-trigger")
            .unwrap()
            .to_str()
            .unwrap()
            .contains("moved")
    );
    let container: Option<Uuid> =
        sqlx::query_scalar("select container_id from object where id = $1")
            .bind(doc)
            .fetch_one(&mut o)
            .await
            .unwrap();
    assert_eq!(container, Some(inner));
    // Into a table is refused.
    let r = c
        .post(app.url(&format!("/ui/nodes/{doc}/move")))
        .form(&[("container", table.to_string())])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 422);

    // Delete the space: its subtree goes with it, the trash shows the space only.
    let r = c
        .post(app.url(&format!("/ui/nodes/{space}/delete")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let v: serde_json::Value = r.json().await.unwrap();
    assert_eq!(v["container"].as_str().unwrap(), home.to_string());
    assert_eq!(get_text(&app, &c, &format!("/d/{doc}")).await.0, 404);
    assert_eq!(get_text(&app, &c, &format!("/s/{space}")).await.0, 404);
    let (_, tree) = get_text(&app, &c, &format!("/ui/tree/{home}?depth=1")).await;
    assert!(!tree.contains("Projects"));
    let (s, trash) = get_text(&app, &c, "/trash").await;
    assert_eq!(s, 200);
    assert!(trash.contains("Projects"), "{trash}");
    assert!(
        !trash.contains("Roadmap"),
        "only the deleted root is listed"
    );
    assert!(trash.contains("deleted by ada"));

    // Restoring a child of a deleted container is refused; restoring the space brings all back.
    let r = c
        .post(app.url(&format!("/ui/nodes/{doc}/restore")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 422);
    let r = c
        .post(app.url(&format!("/ui/nodes/{space}/restore")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(get_text(&app, &c, &format!("/d/{doc}")).await.0, 200);
    let (_, trash) = get_text(&app, &c, "/trash").await;
    assert!(trash.contains("Trash is empty"));

    // Home cannot be deleted, even by those who may write to it.
    let r = c
        .post(app.url(&format!("/ui/nodes/{home}/delete")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 422);
    // Only the master creates top-level spaces.
    let r = c
        .post(app.url("/ui/nodes"))
        .form(&[("container", "root"), ("facet", "space")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 403);
    let m = app.master().await;
    let r = m
        .post(app.url("/ui/nodes"))
        .form(&[("container", "root"), ("facet", "space")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    app.stop().await;
}

#[tokio::test]
async fn workflow_transitions() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let c = app.login("ada", "ada-password-1").await;
    let doc = create_node(&app, &c, home(&app).await, "document").await;
    let (_, page) = get_text(&app, &c, &format!("/d/{doc}")).await;
    assert!(page.contains("badge--open"));
    // draft -> approved is illegal.
    let r = c
        .post(app.url(&format!("/ui/nodes/{doc}/state")))
        .form(&[("state", "approved")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 422);
    // draft -> review is allowed and answers with the new badge and its transitions.
    let r = c
        .post(app.url(&format!("/ui/nodes/{doc}/state")))
        .form(&[("state", "review")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let html = r.text().await.unwrap();
    assert!(
        html.contains("badge--active") && html.contains("approved") && html.contains("draft"),
        "{html}"
    );
    let r = c
        .post(app.url(&format!("/ui/nodes/{doc}/state")))
        .form(&[("state", "nonsense")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 422);
    app.stop().await;
}

#[tokio::test]
async fn restricted_document_is_invisible() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let home = home(&app).await;
    let secret = create_node(&app, &ada, home, "document").await;
    assert_eq!(rename(&app, &ada, secret, "Secret plan").await, 200);
    // Bob sees it before it is restricted.
    let (_, tree) = get_text(&app, &bob, &format!("/ui/tree/{home}?depth=1")).await;
    assert!(tree.contains("Secret plan"));

    // Ada restricts it to herself (as the creator she may).
    let mut tx = facets::db::begin_as(
        &app.pool,
        app.as_master::<Uuid>("select object_id from principal where name = 'ada'", &[])
            .await,
    )
    .await
    .unwrap();
    sqlx::query("select acl_override($1)")
        .bind(secret)
        .execute(&mut *tx)
        .await
        .unwrap();
    sqlx::query("select acl_set_inherits($1, false)")
        .bind(secret)
        .execute(&mut *tx)
        .await
        .unwrap();
    tx.commit().await.unwrap();

    assert_eq!(get_text(&app, &bob, &format!("/d/{secret}")).await.0, 404);
    let (_, tree) = get_text(&app, &bob, &format!("/ui/tree/{home}?depth=1")).await;
    assert!(!tree.contains("Secret plan"));
    let (_, space) = get_text(&app, &bob, &format!("/s/{home}")).await;
    assert!(!space.contains("Secret plan"));
    // Actions on it answer 404, never 403.
    assert_eq!(rename(&app, &bob, secret, "Mine").await, 404);
    let r = bob
        .post(app.url(&format!("/ui/nodes/{secret}/delete")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    // Ada still has it; so does the master.
    assert_eq!(get_text(&app, &ada, &format!("/d/{secret}")).await.0, 200);
    let m = app.master().await;
    assert_eq!(get_text(&app, &m, &format!("/d/{secret}")).await.0, 200);
    app.stop().await;
}

#[tokio::test]
async fn pages_render_in_the_layout_and_errors_are_styled() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let c = app.login("ada", "ada-password-1").await;
    let r = c.get(app.url("/")).send().await.unwrap();
    assert_eq!(r.status(), 303);
    let home_url = location(&r);
    let (s, html) = get_text(&app, &c, &home_url).await;
    assert_eq!(s, 200);
    assert!(
        html.contains("id=\"sidebar\"") && html.contains("Welcome") && html.contains("Companies")
    );
    // A boosted navigation gets only the page.
    let r = c
        .get(app.url(&home_url))
        .header("hx-request", "true")
        .header("hx-boosted", "true")
        .send()
        .await
        .unwrap();
    let html = r.text().await.unwrap();
    assert!(html.contains("id=\"page\"") && !html.contains("id=\"sidebar\""));
    // Unknown pages: a styled 404 inside the layout.
    let (s, html) = get_text(&app, &c, &format!("/d/{}", Uuid::new_v4())).await;
    assert_eq!(s, 404);
    assert!(html.contains("Page not found") && html.contains("id=\"sidebar\""));
    let (s, _) = get_text(&app, &c, "/nothing/here").await;
    assert_eq!(s, 404);
    // Fragments answer short errors.
    let (s, body) = get_text(&app, &c, &format!("/ui/tree/{}", Uuid::new_v4())).await;
    assert_eq!(s, 404);
    assert!(!body.contains("<html"));
    app.stop().await;
}

/// The load test reads how long a request waited for a database connection.
#[tokio::test]
async fn every_response_says_how_long_it_waited_for_a_connection() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let c = app.login("ada", "ada-password-1").await;
    for path in ["/", "/trash", "/d/00000000-0000-7000-8000-00000000ffff"] {
        let r = c.get(app.url(path)).send().await.unwrap();
        let timing = r
            .headers()
            .get("server-timing")
            .unwrap_or_else(|| panic!("{path}: no Server-Timing header"))
            .to_str()
            .unwrap()
            .to_string();
        let ms: f64 = timing
            .strip_prefix("pool;dur=")
            .unwrap_or_else(|| panic!("{timing}"))
            .parse()
            .unwrap();
        assert!((0.0..5000.0).contains(&ms), "{timing}");
    }
}
