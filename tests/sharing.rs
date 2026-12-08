//! Sharing (restrict, stop inheriting, grant to users and groups, remove) and activity.

mod common;

use common::*;
use uuid::Uuid;

async fn share(
    app: &TestApp,
    c: &reqwest::Client,
    id: Uuid,
    action: &str,
    form: &[(&str, String)],
) -> (u16, String) {
    let r = c
        .post(app.url(&format!("/ui/share/{id}/{action}")))
        .form(form)
        .send()
        .await
        .unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

#[tokio::test]
async fn restrict_inherit_grant_and_remove() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let cy_id = app.create_user("cy", "cy-password-12").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let cy = app.login("cy", "cy-password-12").await;
    let master = app.master().await;
    let home = home(&app).await;

    let doc = create_node(&app, &ada, home, "document").await;
    rename(&app, &ada, doc, "Plans").await;
    let path = format!("/d/{doc}");

    // Everyone in Home can read it; the dialog says where access comes from.
    let (s, html) = get_text(&app, &ada, &format!("/ui/share/{doc}")).await;
    assert_eq!(s, 200);
    assert!(html.contains("Inherits access"), "{html}");
    assert!(html.contains("Restrict access"));
    assert_eq!(get_text(&app, &bob, &path).await.0, 200);

    // Bob is not an admin of it: a read-only summary, and he cannot change anything.
    let (s, html) = get_text(&app, &bob, &format!("/ui/share/{doc}")).await;
    assert_eq!(s, 200);
    assert!(html.contains("Ask someone with full access"));
    assert!(!html.contains("Restrict access"));
    assert_eq!(share(&app, &bob, doc, "restrict", &[]).await.0, 403);

    // Restrict: Bob loses access, Ada keeps it, the master still sees it.
    let (s, html) = share(&app, &ada, doc, "restrict", &[]).await;
    assert_eq!(s, 200, "{html}");
    assert!(html.contains("Restricted"));
    // The list never reads as empty: Ada is on it, marked as herself, and the dialog says
    // that the workspace administrator keeps access.
    assert!(!html.contains("Nobody has access"), "{html}");
    assert!(html.contains("share-entry__you"), "{html}");
    assert!(html.contains("ada"), "{html}");
    assert!(
        html.contains("The workspace administrator always has access"),
        "{html}"
    );
    // The master reads the same page with themselves on the list.
    let (_, html) = get_text(&app, &master, &format!("/ui/share/{doc}")).await;
    assert!(html.contains("share-entry__you"), "{html}");
    assert!(html.contains("Workspace administrator"), "{html}");
    assert!(!html.contains("Nobody has access"), "{html}");
    assert_eq!(get_text(&app, &bob, &path).await.0, 404);
    assert_eq!(
        get_text(&app, &bob, &format!("/ui/share/{doc}")).await.0,
        404
    );
    assert_eq!(get_text(&app, &ada, &path).await.0, 200);
    assert_eq!(get_text(&app, &master, &path).await.0, 200);

    // Grant to Bob (can view): read but not write.
    let (s, html) = share(
        &app,
        &ada,
        doc,
        "grant",
        &[("principal", bob_id.to_string()), ("rights", "1".into())],
    )
    .await;
    assert_eq!(s, 200, "{html}");
    assert!(html.contains("bob"));
    assert_eq!(get_text(&app, &bob, &path).await.0, 200);
    assert_eq!(rename(&app, &bob, doc, "Bob's").await, 403);

    // Upgrade Bob to can edit.
    share(
        &app,
        &ada,
        doc,
        "grant",
        &[("principal", bob_id.to_string()), ("rights", "7".into())],
    )
    .await;
    assert_eq!(rename(&app, &bob, doc, "Plans v2").await, 200);

    // Grant to a group: Cy gets access through membership.
    assert_eq!(get_text(&app, &cy, &path).await.0, 404);
    let team: Uuid = app
        .as_master("select principal_create('group', 'team')::text::uuid", &[])
        .await;
    app.exec_as(
        facets::auth::SYSTEM,
        &[("select group_set_member($1, $2, true)", &[team, cy_id])],
    )
    .await;
    let (s, _) = share(
        &app,
        &ada,
        doc,
        "grant",
        &[("principal", team.to_string()), ("rights", "1".into())],
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(get_text(&app, &cy, &path).await.0, 200);

    // Remove Bob.
    share(
        &app,
        &ada,
        doc,
        "grant",
        &[("principal", bob_id.to_string()), ("rights", "0".into())],
    )
    .await;
    assert_eq!(get_text(&app, &bob, &path).await.0, 404);

    // Unknown levels and principals are refused.
    assert_eq!(
        share(
            &app,
            &ada,
            doc,
            "grant",
            &[("principal", bob_id.to_string()), ("rights", "3".into())]
        )
        .await
        .0,
        400
    );
    assert_eq!(
        share(
            &app,
            &ada,
            doc,
            "grant",
            &[
                ("principal", Uuid::new_v4().to_string()),
                ("rights", "1".into())
            ]
        )
        .await
        .0,
        422
    );

    // Inherit again: Bob regains access through Home.
    let (s, html) = share(&app, &ada, doc, "inherit", &[("inherits", "true".into())]).await;
    assert_eq!(s, 200);
    assert!(
        html.contains("Own settings, plus inherited access"),
        "{html}"
    );
    assert_eq!(get_text(&app, &bob, &path).await.0, 200);

    // The listing shows inherited entries (everyone) as not editable, direct ones editable.
    let (_, html) = get_text(&app, &ada, &format!("/ui/share/{doc}")).await;
    assert!(html.contains("inherited"));
    assert!(html.contains("Everyone"));

    // Stop inheriting again: the caller (Ada) keeps full access.
    let (s, _) = share(&app, &ada, doc, "inherit", &[]).await;
    assert_eq!(s, 200);
    assert_eq!(get_text(&app, &bob, &path).await.0, 404);
    assert_eq!(rename(&app, &ada, doc, "Still mine").await, 200);

    // Activity lists the changes newest first, with words.
    let (s, html) = get_text(&app, &ada, &format!("/ui/activity/{doc}")).await;
    assert_eq!(s, 200);
    assert!(html.contains("restricted access"), "{html}");
    assert!(html.contains("changed Title"), "{html}");
    assert!(html.contains("gave team can view"), "{html}");
    assert!(html.contains("removed access for bob"), "{html}");
    assert!(html.contains("created this"));
    let first = html.find("changed Title").unwrap();
    let created = html.find("created this").unwrap();
    assert!(first < created, "newest first");
    // Activity of an unreadable object is 404.
    assert_eq!(
        get_text(&app, &bob, &format!("/ui/activity/{doc}")).await.0,
        404
    );
    let _ = ada_id;
    app.stop().await;
}

#[tokio::test]
async fn rows_can_be_shared_and_states_show_in_activity() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let home = home(&app).await;

    let t = create_node(&app, &ada, home, "datatable").await;
    let (s, row) = api_send(
        &app,
        &ada,
        reqwest::Method::POST,
        &format!("/api/tables/{t}/rows"),
        serde_json::json!({}),
    )
    .await;
    assert_eq!(s, 201);
    let row: Uuid = row["id"].as_str().unwrap().parse().unwrap();

    let (s, html) = get_text(&app, &ada, &format!("/ui/share/{row}")).await;
    assert_eq!(s, 200, "{html}");
    let (s, _) = share(&app, &ada, row, "restrict", &[]).await;
    assert_eq!(s, 200);
    let (s, _) = api_get(&app, &bob, &format!("/api/tables/{t}/rows/{row}")).await;
    assert_eq!(s, 404);
    let (_, rows) = api_get(&app, &bob, &format!("/api/tables/{t}/rows")).await;
    assert_eq!(rows["incomplete"], true);

    // A document's workflow transition appears in its activity.
    let doc = create_node(&app, &ada, home, "document").await;
    let r = ada
        .post(app.url(&format!("/ui/nodes/{doc}/state")))
        .form(&[("state", "review")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let (_, html) = get_text(&app, &ada, &format!("/ui/activity/{doc}")).await;
    assert!(html.contains("set state to review"), "{html}");
    app.stop().await;
}
