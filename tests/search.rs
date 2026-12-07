//! Search and the quick-open palette, including isolation of restricted documents.

mod common;

use common::*;
use uuid::Uuid;

#[tokio::test]
async fn search_and_palette_find_text_and_titles_and_respect_rights() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let home = home(&app).await;

    let open: Uuid = {
        let mut tx = facets::db::begin_as(&app.pool, ada_id).await.unwrap();
        let open: Uuid = sqlx::query_scalar(
            "select document_create($1, 'Roadmap', 'We plan the zeppelin launch for spring.')",
        )
        .bind(home)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        open
    };
    let secret: Uuid = {
        let mut tx = facets::db::begin_as(&app.pool, ada_id).await.unwrap();
        let id: Uuid = sqlx::query_scalar(
            "select document_create($1, 'Salaries', 'The zeppelin budget is secret.')",
        )
        .bind(home)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    };
    app.restrict(ada_id, secret).await;

    // Ada finds both by a word from the text, with a highlighted snippet.
    let (s, html) = get_text(&app, &ada, "/search?q=zeppelin").await;
    assert_eq!(s, 200);
    assert!(html.contains(&open.to_string()) && html.contains(&secret.to_string()));
    assert!(html.contains("<mark>zeppelin</mark>"), "{html}");
    assert!(html.contains("2 results"));

    // Bob finds only the open one, in search and in the palette, and not by title either.
    let (_, html) = get_text(&app, &bob, "/search?q=zeppelin").await;
    assert!(html.contains(&open.to_string()));
    assert!(!html.contains(&secret.to_string()));
    assert!(html.contains("1 result"));
    let (_, html) = get_text(&app, &bob, "/ui/palette?q=zeppelin").await;
    assert!(html.contains(&open.to_string()));
    assert!(!html.contains(&secret.to_string()));
    let (_, html) = get_text(&app, &bob, "/ui/palette?q=Salaries").await;
    assert!(!html.contains(&secret.to_string()));
    assert!(html.contains("No results"));
    // Nor in the tree.
    let (_, html) = get_text(&app, &bob, &format!("/ui/tree/{home}")).await;
    assert!(!html.contains(&secret.to_string()));
    assert!(html.contains(&open.to_string()));

    // Titles of spaces and tables match too; the palette finds by title prefix.
    let (_, html) = get_text(&app, &ada, "/ui/palette?q=road").await;
    assert!(html.contains(&open.to_string()));
    let (_, html) = get_text(&app, &ada, "/search?q=Home").await;
    assert!(html.contains(&home.to_string()));

    // An empty palette query lists recently changed objects the caller can open.
    let (_, html) = get_text(&app, &bob, "/ui/palette?q=").await;
    assert!(html.contains("Recently changed"));
    assert!(html.contains(&open.to_string()));
    assert!(!html.contains(&secret.to_string()));

    // Deleted documents are not found.
    let r = ada
        .post(app.url(&format!("/ui/nodes/{open}/delete")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let (_, html) = get_text(&app, &bob, "/search?q=zeppelin").await;
    assert!(html.contains("No results"));

    // Search syntax that is not valid tsquery input does not fail.
    let (s, _) = get_text(&app, &ada, "/search?q=%22%26%7C!(").await;
    assert_eq!(s, 200);
    // Unauthenticated: the page redirects, the fragment is 401.
    let anon = app.client();
    assert_eq!(
        anon.get(app.url("/search?q=x"))
            .send()
            .await
            .unwrap()
            .status(),
        303
    );
    assert_eq!(
        anon.get(app.url("/ui/palette?q=x"))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    app.stop().await;
}
