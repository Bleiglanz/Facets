//! Messages and the comment right: posting needs "comment" and works without "write";
//! the server validates the content and derives the text and the mentions itself.

mod common;

use common::*;
use serde_json::{Value, json};
use uuid::Uuid;

fn text(s: &str) -> Value {
    json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": s}]}]})
}

/// Posts and answers the status and the new message's id (from the HTML).
async fn post(
    app: &TestApp,
    c: &reqwest::Client,
    container: Uuid,
    content: Value,
) -> (u16, String) {
    let r = c
        .post(app.url(&format!("/ui/messages/{container}")))
        .json(&json!({ "content": content }))
        .send()
        .await
        .unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

fn id_of(html: &str) -> Uuid {
    let at = html.find("data-id=\"").expect("a message") + 9;
    html[at..at + 36].parse().unwrap()
}

async fn post_ok(app: &TestApp, c: &reqwest::Client, container: Uuid, s: &str) -> Uuid {
    let (status, html) = post(app, c, container, text(s)).await;
    assert_eq!(status, 201, "{html}");
    id_of(&html)
}

async fn grant(app: &TestApp, c: &reqwest::Client, id: Uuid, who: Uuid, rights: i32) {
    let r = c
        .post(app.url(&format!("/ui/share/{id}/grant")))
        .form(&[
            ("principal", who.to_string()),
            ("rights", rights.to_string()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
}

/// Notifications are private to their principal, also from the master: count as the owner.
async fn notified(app: &TestApp, object: Uuid, kind: &str, who: Option<Uuid>) -> i64 {
    let mut c = app.owner().await;
    sqlx::query_scalar(
        "select count(*) from notification
         where object_id = $1 and kind = $2 and ($3::uuid is null or principal_id = $3)",
    )
    .bind(object)
    .bind(kind)
    .bind(who)
    .fetch_one(&mut c)
    .await
    .unwrap()
}

struct World {
    app: TestApp,
    ada: reqwest::Client,
    bob: reqwest::Client,
    cy: reqwest::Client,
    bob_id: Uuid,
    cy_id: Uuid,
    doc: Uuid,
}

/// Ada owns a restricted document; Bob may comment on it, Cy may only read it.
async fn world() -> World {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let cy_id = app.create_user("cy", "cy-password-12").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let cy = app.login("cy", "cy-password-12").await;
    let home = home(&app).await;
    let doc = create_node(&app, &ada, home, "document").await;
    rename(&app, &ada, doc, "Plans").await;
    app.restrict(ada_id, doc).await;
    grant(&app, &ada, doc, bob_id, 3).await;
    grant(&app, &ada, doc, cy_id, 1).await;
    World {
        app,
        ada,
        bob,
        cy,
        bob_id,
        cy_id,
        doc,
    }
}

#[tokio::test]
async fn commenting_needs_the_comment_right_and_not_write() {
    let w = world().await;
    let app = &w.app;
    let path = format!("/d/{}", w.doc);

    // Bob can comment, although he cannot change the document.
    assert_eq!(rename(app, &w.bob, w.doc, "Bob's plans").await, 403);
    let (s, page) = get_text(app, &w.bob, &path).await;
    assert_eq!(s, 200);
    assert!(
        page.contains("data-composer"),
        "a commenter gets the composer"
    );
    let m = post_ok(app, &w.bob, w.doc, "Looks good to me").await;

    // Cy reads the comment but cannot add one, and is told so.
    let (s, page) = get_text(app, &w.cy, &path).await;
    assert_eq!(s, 200);
    assert!(page.contains("Looks good to me"));
    assert!(!page.contains("data-composer"));
    assert!(page.contains("but not add any"));
    assert_eq!(post(app, &w.cy, w.doc, text("me too")).await.0, 403);

    // Someone without access cannot tell that the document exists.
    app.create_user("dee", "dee-password-1").await;
    let dee = app.login("dee", "dee-password-1").await;
    assert_eq!(post(app, &dee, w.doc, text("hello")).await.0, 404);
    assert_eq!(
        get_text(app, &dee, &format!("/ui/messages/{}", w.doc))
            .await
            .0,
        404
    );
    assert_eq!(
        get_text(app, &dee, &format!("/ui/message/{m}")).await.0,
        404
    );
    assert_eq!(get_text(app, &dee, &format!("/m/{m}")).await.0, 404);

    // The share dialog names the level.
    let (_, dialog) = get_text(app, &w.ada, &format!("/ui/share/{}", w.doc)).await;
    assert!(dialog.contains("Can comment"), "{dialog}");

    // The permanent address of a comment leads to its page.
    let r = w.bob.get(app.url(&format!("/m/{m}"))).send().await.unwrap();
    assert_eq!(r.status().as_u16(), 303);
    assert_eq!(location(&r), format!("/d/{}#m-{m}", w.doc));
    w.app.stop().await;
}

#[tokio::test]
async fn content_is_validated_and_text_and_mentions_are_derived_by_the_server() {
    let w = world().await;
    let app = &w.app;

    // Node types, marks and attributes outside the closed set are refused.
    for bad in [
        json!({"type": "doc", "content": [{"type": "heading", "attrs": {"level": 1}, "content": [{"type": "text", "text": "x"}]}]}),
        json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "image", "attrs": {"src": "x"}}]}]}),
        json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "x", "marks": [{"type": "underline"}]}]}]}),
        json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": "x", "marks": [{"type": "link", "attrs": {"href": "javascript:alert(1)"}}]}]}]}),
        json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "mention", "attrs": {"id": "nobody"}}]}]}),
        json!({"type": "paragraph"}),
        json!("just text"),
        text("   "),
    ] {
        let (s, body) = post(app, &w.bob, w.doc, bad.clone()).await;
        assert_eq!(s, 422, "{bad} -> {body}");
    }
    // An attribute the editor does not write is refused, not dropped.
    let styled = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": "x", "marks": [{"type": "bold", "attrs": {"style": "color:red"}}]}]}]});
    assert_eq!(post(app, &w.bob, w.doc, styled).await.0, 422);
    let long = "x".repeat(20_001);
    assert_eq!(post(app, &w.bob, w.doc, text(&long)).await.0, 422);

    // Markup in text is text; the stored body and the mention edges come from the server,
    // whatever the client claims.
    let content = json!({"type": "doc", "content": [
        {"type": "paragraph", "content": [
            {"type": "text", "text": "Hi "},
            {"type": "mention", "attrs": {"id": w.cy_id, "label": "the boss", "facet": "user"}},
            {"type": "text", "text": " <script>alert(1)</script> ", "marks": [{"type": "bold"}]},
            {"type": "mention", "attrs": {"id": w.doc}},
        ]},
        {"type": "bulletList", "content": [{"type": "listItem", "content": [
            {"type": "paragraph", "content": [{"type": "text", "text": "one"}]}]}]},
    ]});
    let r = w
        .bob
        .post(app.url(&format!("/ui/messages/{}", w.doc)))
        .json(&json!({"content": content, "body": "forged", "mentions": [w.bob_id]}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 201);
    let html = r.text().await.unwrap();
    let m = id_of(&html);
    assert!(
        html.contains("@cy"),
        "the current name, not the label: {html}"
    );
    assert!(!html.contains("the boss"));
    assert!(html.contains("&lt;script&gt;"), "{html}");
    assert!(!html.contains("<script>"));
    assert!(
        html.contains("Plans"),
        "a linked page shows its title: {html}"
    );

    let body: String = app
        .as_master(
            "select body from message where object_id = $1::uuid",
            &[&m.to_string()],
        )
        .await;
    assert!(
        body.starts_with("Hi @cy <script>alert(1)</script> [document]"),
        "{body}"
    );
    assert!(body.contains("one"));
    let stored: Value = app
        .as_master(
            "select content from message where object_id = $1::uuid",
            &[&m.to_string()],
        )
        .await;
    assert!(
        !stored.to_string().contains("the boss"),
        "labels are not stored: {stored}"
    );
    assert!(
        !stored.to_string().contains("color:red"),
        "unknown attributes are dropped: {stored}"
    );
    let edges: i64 = app
        .as_master(
            "select count(*) from edge where src = $1::uuid and kind = 'mention'",
            &[&m.to_string()],
        )
        .await;
    assert_eq!(edges, 2, "cy and the document, not the forged list");

    // Cy is told; Bob, who was in the forged list, is not.
    assert_eq!(notified(app, m, "mention", Some(w.cy_id)).await, 1);
    assert_eq!(notified(app, m, "mention", None).await, 1);

    // A mention of something the reader cannot see renders without its title.
    let secret = create_node(app, &w.ada, home(app).await, "document").await;
    rename(app, &w.ada, secret, "Secret merger").await;
    let ada_id: Uuid = app
        .as_master("select object_id from principal where name = 'ada'", &[])
        .await;
    app.restrict(ada_id, secret).await;
    let with_secret = json!({"type": "doc", "content": [{"type": "paragraph", "content": [
        {"type": "text", "text": "see "}, {"type": "mention", "attrs": {"id": secret}}]}]});
    let (s, html) = post(app, &w.ada, w.doc, with_secret).await;
    assert_eq!(s, 201);
    assert!(html.contains("Secret merger"));
    let (_, list) = get_text(app, &w.bob, &format!("/ui/messages/{}", w.doc)).await;
    assert!(!list.contains("Secret merger"), "{list}");
    assert!(list.contains("No access"));
    w.app.stop().await;
}

#[tokio::test]
async fn edit_is_for_the_author_and_delete_for_author_and_admin() {
    let w = world().await;
    let app = &w.app;
    let m = post_ok(app, &w.bob, w.doc, "first draft").await;
    let edit = |c: &reqwest::Client, id: Uuid, s: &str| {
        let req = c
            .post(app.url(&format!("/ui/messages/{id}/edit")))
            .json(&json!({"content": text(s)}));
        async move {
            let r = req.send().await.unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    let delete = |c: &reqwest::Client, id: Uuid| {
        let req = c.post(app.url(&format!("/ui/messages/{id}/delete")));
        async move { req.send().await.unwrap().status().as_u16() }
    };

    // Not even the admin of the document edits someone else's words.
    assert_eq!(edit(&w.ada, m, "hijacked").await.0, 403);
    assert_eq!(edit(&w.cy, m, "hijacked").await.0, 403);
    let (s, html) = edit(&w.bob, m, "second draft").await;
    assert_eq!(s, 200, "{html}");
    assert!(html.contains("second draft") && html.contains("(edited)"));
    assert_eq!(edit(&w.bob, m, "  ").await.0, 422);

    // The source for the composer is the stored content.
    let (s, src) = api_get(app, &w.bob, &format!("/ui/message/{m}/source")).await;
    assert_eq!(s, 200);
    assert_eq!(src["content"][0]["content"][0]["text"], "second draft");

    // Cy can neither edit nor delete; the tools are not offered to him either.
    assert_eq!(delete(&w.cy, m).await, 403);
    let (_, list) = get_text(app, &w.cy, &format!("/ui/messages/{}", w.doc)).await;
    assert!(!list.contains("data-msg-action=\"delete\""));
    assert!(!list.contains("data-msg-action=\"edit\""));
    // Ada administers the document: she may delete, not edit.
    let (_, list) = get_text(app, &w.ada, &format!("/ui/messages/{}", w.doc)).await;
    assert!(list.contains("data-msg-action=\"delete\""));
    assert!(!list.contains("data-msg-action=\"edit\""));

    let m2 = post_ok(app, &w.bob, w.doc, "to be removed by its author").await;
    assert_eq!(delete(&w.bob, m2).await, 204);
    assert_eq!(delete(&w.ada, m).await, 204);
    assert_eq!(
        get_text(app, &w.bob, &format!("/ui/message/{m}")).await.0,
        404
    );
    let (_, list) = get_text(app, &w.bob, &format!("/ui/messages/{}", w.doc)).await;
    assert!(!list.contains("class=\"msg\""), "{list}");

    // An author who lost the comment right can no longer edit.
    let m3 = post_ok(app, &w.bob, w.doc, "before the demotion").await;
    grant(app, &w.ada, w.doc, w.bob_id, 1).await;
    assert_eq!(edit(&w.bob, m3, "after").await.0, 403);
    w.app.stop().await;
}

#[tokio::test]
async fn comments_have_no_threads_and_messages_no_permissions_of_their_own() {
    let w = world().await;
    let app = &w.app;
    let m = post_ok(app, &w.bob, w.doc, "a comment").await;

    // A comment on a comment is one thread level; a reply to that reply is refused.
    let reply = post_ok(app, &w.ada, m, "a reply").await;
    assert_eq!(post(app, &w.bob, reply, text("too deep")).await.0, 422);

    // The author of the first message is told about the reply.
    assert_eq!(notified(app, reply, "reply", Some(w.bob_id)).await, 1);

    // A message can never become an override point, nor be moved or shared.
    let r = w
        .ada
        .post(app.url(&format!("/ui/share/{m}/restrict")))
        .send()
        .await
        .unwrap();
    assert!(matches!(r.status().as_u16(), 404 | 422), "{}", r.status());
    let mut owner = app.owner().await;
    let acls: i64 = sqlx::query_scalar("select count(*) from acl where owner_object = $1")
        .bind(m)
        .fetch_one(&mut owner)
        .await
        .unwrap();
    assert_eq!(acls, 0);

    // Messages cannot be posted on a space or a table.
    let home = home(app).await;
    assert_eq!(post(app, &w.ada, home, text("hello")).await.0, 422);
    let table = create_node(app, &w.ada, home, "datatable").await;
    assert_eq!(post(app, &w.ada, table, text("hello")).await.0, 422);

    // ... but on a row, and the row page shows them.
    let (s, row) = api_send(
        app,
        &w.ada,
        reqwest::Method::POST,
        &format!("/api/tables/{table}/rows"),
        json!({}),
    )
    .await;
    assert!(s.is_success(), "{row}");
    let row_id: Uuid = row["id"].as_str().unwrap().parse().unwrap();
    post_ok(app, &w.ada, row_id, "about this row").await;
    let (s, page) = get_text(app, &w.ada, &format!("/t/{table}/r/{row_id}")).await;
    assert_eq!(s, 200);
    assert!(page.contains("about this row"));
    let (s, panel) = get_text(app, &w.ada, &format!("/t/{table}/r/{row_id}?panel=1")).await;
    assert_eq!(s, 200);
    assert!(panel.contains("about this row") && panel.contains("data-composer"));
    w.app.stop().await;
}

#[tokio::test]
async fn paging_by_keyset_is_stable_while_messages_arrive() {
    let w = world().await;
    let app = &w.app;
    let mut ids = Vec::new();
    for i in 0..120 {
        ids.push(post_ok(app, &w.bob, w.doc, &format!("message number {i:03}")).await);
    }
    let seen = |html: &str| -> Vec<Uuid> {
        html.match_indices("data-id=\"")
            .map(|(at, _)| html[at + 9..at + 45].parse().unwrap())
            .collect()
    };
    let base = format!("/ui/messages/{}", w.doc);

    // The newest page: the last 50, oldest first, with the control for the page before.
    let (_, first) = get_text(app, &w.cy, &base).await;
    let page1 = seen(&first);
    assert_eq!(page1, ids[70..120]);
    assert!(first.contains("data-msg-more"));

    // New messages arrive between the pages: the older pages do not shift.
    for i in 0..7 {
        post_ok(app, &w.ada, w.doc, &format!("late {i}")).await;
    }
    let (_, second) = get_text(app, &w.cy, &format!("{base}?before={}", page1[0])).await;
    let page2 = seen(&second);
    assert_eq!(page2, ids[20..70]);
    let (_, third) = get_text(app, &w.cy, &format!("{base}?before={}", page2[0])).await;
    assert_eq!(seen(&third), ids[0..20]);
    assert!(
        !third.contains("data-msg-more"),
        "nothing before the first message"
    );

    // A deleted cursor message still pages: the cursor is a position, not a row.
    let r = w
        .bob
        .post(app.url(&format!("/ui/messages/{}/delete", ids[20])))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 204);
    let (_, again) = get_text(app, &w.cy, &format!("{base}?before={}", ids[20])).await;
    assert_eq!(seen(&again), ids[0..20]);

    // The document page itself carries only the newest page.
    let (_, page) = get_text(app, &w.cy, &format!("/d/{}", w.doc)).await;
    assert_eq!(page.matches("<article class=\"msg\"").count(), 50);
    w.app.stop().await;
}

#[tokio::test]
async fn changed_messages_come_in_one_answer_and_each_reader_gets_their_own_controls() {
    let w = world().await;
    let app = &w.app;
    let first = post_ok(app, &w.bob, w.doc, "alpha note").await;
    let second = post_ok(app, &w.ada, w.doc, "beta note").await;
    let gone = post_ok(app, &w.bob, w.doc, "gamma note").await;
    let (s, _) = post(
        app,
        &w.bob,
        w.doc,
        json!({"type": "doc", "content": [{"type": "paragraph", "content": [
            {"type": "text", "text": "ask "},
            {"type": "mention", "attrs": {"id": w.cy_id.to_string()}}]}]}),
    )
    .await;
    assert_eq!(s, 201);
    let r = w
        .bob
        .post(app.url(&format!("/ui/messages/{gone}/delete")))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    let changed = |c: &reqwest::Client, container: Uuid, ids: String| {
        let req = c.get(app.url(&format!("/ui/messages/{container}/changed?ids={ids}")));
        async move {
            let r = req.send().await.unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };

    // The named messages, oldest first, whatever the order asked in; the deleted one and
    // an unknown one are simply not there.
    let unknown = Uuid::from_u128(7);
    let ids = format!("{second},{gone},{first},{unknown},{first}");
    let (s, html) = changed(&w.bob, w.doc, ids.clone()).await;
    assert_eq!(s, 200, "{html}");
    assert_eq!(html.matches("<article").count(), 2, "{html}");
    assert!(html.find("alpha note").unwrap() < html.find("beta note").unwrap());
    assert!(!html.contains("gamma note"));

    // The text is the same for every reader; the controls are each reader's own.
    let own = |html: &str, id: Uuid| {
        let at = html.find(&format!("data-id=\"{id}\"")).unwrap();
        let end = html[at..].find("</article>").unwrap();
        html[at..at + end].to_string()
    };
    let (_, for_cy) = changed(&w.cy, w.doc, ids.clone()).await;
    let (_, for_ada) = changed(&w.ada, w.doc, ids.clone()).await;
    assert!(for_cy.contains("alpha note") && for_ada.contains("alpha note"));
    assert!(
        own(&html, first).contains("data-msg-action=\"edit\""),
        "bob edits his own"
    );
    assert!(!own(&for_cy, first).contains("data-msg-action=\"edit\""));
    assert!(!own(&for_cy, first).contains("data-msg-action=\"delete\""));
    assert!(!own(&for_ada, first).contains("data-msg-action=\"edit\""));
    assert!(
        own(&for_ada, first).contains("data-msg-action=\"delete\""),
        "the admin deletes"
    );

    // An edit is seen at once, by everyone: the remembered rendering is not served again.
    let r = w
        .bob
        .post(app.url(&format!("/ui/messages/{first}/edit")))
        .json(&json!({"content": text("alpha rewritten")}))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    for c in [&w.bob, &w.cy, &w.ada] {
        let (_, html) = changed(c, w.doc, first.to_string()).await;
        assert!(
            html.contains("alpha rewritten") && !html.contains("alpha note"),
            "{html}"
        );
        assert!(html.contains("(edited)"));
    }
    // A mention is rendered for each reader, with the name as it is now.
    let page =
        w.cy.get(app.url(&format!("/ui/messages/{}", w.doc)))
            .send()
            .await
            .unwrap()
            .text()
            .await
            .unwrap();
    assert!(page.contains("ask ") && page.contains("@cy"), "{page}");

    // Only messages of the container named; nothing of a place the reader cannot read.
    let other = create_node(app, &w.ada, home(app).await, "document").await;
    let elsewhere = post_ok(app, &w.ada, other, "delta note").await;
    let (s, html) = changed(&w.ada, w.doc, elsewhere.to_string()).await;
    assert_eq!((s, html.matches("<article").count()), (200, 0));
    app.create_user("dee", "dee-password-1").await;
    let dee = app.login("dee", "dee-password-1").await;
    let (s, html) = changed(&dee, w.doc, ids).await;
    assert!(s == 404 || !html.contains("alpha"), "{s} {html}");
    assert!(!html.contains("beta note"));

    // No ids: nothing. Not an id, or too many: refused.
    let (s, html) = changed(&w.bob, w.doc, String::new()).await;
    assert_eq!((s, html.as_str()), (200, ""));
    assert_eq!(changed(&w.bob, w.doc, "nonsense".into()).await.0, 400);
    let many: Vec<String> = (0..51u128)
        .map(|n| Uuid::from_u128(n + 100).to_string())
        .collect();
    assert_eq!(changed(&w.bob, w.doc, many.join(",")).await.0, 400);
    assert_eq!(changed(&w.bob, w.doc, many[1..].join(",")).await.0, 200);
}
