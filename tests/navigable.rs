//! Navigable spaces (implementation3.md section 1.3): the directory and the space that
//! holds direct messages are spaces in the data model and never places. Every list of
//! spaces to navigate to or to pick from leaves them out, for ordinary users and for the
//! master alike.

mod common;

use common::*;
use uuid::Uuid;

async fn core(app: &TestApp, name: &str) -> Uuid {
    app.as_master::<Uuid>("select object_id from core_ref where name = $1", &[name])
        .await
}

async fn text(c: &reqwest::Client, app: &TestApp, path: &str) -> String {
    let res = c.get(app.url(path)).send().await.unwrap();
    assert_eq!(res.status(), 200, "{path}");
    res.text().await.unwrap()
}

#[tokio::test]
async fn system_spaces_are_never_offered_as_places() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let master = app.master().await;
    let home = home(&app).await;
    let directory = core(&app, "directory").await;
    let direct = core(&app, "direct").await;

    // Names that the searches below find together with the system spaces.
    let office = create_node(&app, &ada, home, "space").await;
    rename(&app, &ada, office, "Direction office").await;
    let private = create_node(&app, &ada, home, "space").await;
    rename(&app, &ada, private, "Directors only").await;
    app.restrict(ada_id, private).await;
    let gone = create_node(&app, &ada, home, "space").await;
    rename(&app, &ada, gone, "Directory of old things").await;
    let inside_gone = create_node(&app, &ada, gone, "space").await;
    rename(&app, &ada, inside_gone, "Direct descendants").await;
    let res = ada
        .post(app.url(&format!("/ui/nodes/{gone}/delete")))
        .send()
        .await
        .unwrap();
    assert!(res.status().is_success(), "{}", res.status());
    let doc = create_node(&app, &ada, office, "document").await;
    // A direct conversation exists, so that the space that holds them is not empty.
    let res = ada
        .post(app.url(&format!("/ui/dm/{bob_id}")))
        .send()
        .await
        .unwrap();
    assert!(
        res.status().is_success() || res.status().is_redirection(),
        "{}",
        res.status()
    );

    for (who, client, sees_private) in [
        ("ada", &ada, true),
        ("bob", &bob, false),
        ("master", &master, true),
    ] {
        let lists = [
            ("sidebar", "/ui/tree/root".to_string()),
            ("move dialog", format!("/ui/move/{doc}")),
            ("make a ticket", format!("/ui/derive/{doc}?to=ticket")),
            ("embed picker", "/ui/embed-sources?q=".to_string()),
            (
                "embed picker, searched",
                "/ui/embed-sources?q=Dir".to_string(),
            ),
            (
                "palette, spaces",
                "/ui/palette?q=Dir&type=space".to_string(),
            ),
            ("palette, everything", "/ui/palette?q=Dir&type=".to_string()),
            ("palette, recent", "/ui/palette?q=&type=".to_string()),
            ("search, spaces", "/search?q=Dir&type=space".to_string()),
            ("search, everything", "/search?q=Dir".to_string()),
        ];
        for (name, path) in &lists {
            // Bob cannot read Ada's document: its dialogs are not his.
            if who == "bob" && path.contains(&doc.to_string()) && !path.starts_with("/ui/move") {
                continue;
            }
            let res = client.get(app.url(path)).send().await.unwrap();
            if who == "bob" && path.starts_with("/ui/move") {
                continue;
            }
            assert_eq!(res.status(), 200, "{who}: {name}");
            let body = res.text().await.unwrap();
            for (what, id) in [
                ("the directory", directory),
                ("the direct-message space", direct),
                ("a deleted space", gone),
                ("a space inside a deleted space", inside_gone),
            ] {
                assert!(
                    !body.contains(&id.to_string()),
                    "{who}: {name} offers {what}"
                );
            }
            if !sees_private {
                assert!(
                    !body.contains(&private.to_string()),
                    "{who}: {name} offers a space that is not readable"
                );
            }
        }
        // The same lists do offer what is a place.
        for path in [
            "/ui/embed-sources?q=Dir",
            "/ui/palette?q=Dir&type=space",
            "/search?q=Dir&type=space",
        ] {
            let body = text(client, &app, path).await;
            assert!(
                body.contains(&office.to_string()),
                "{who}: {path} lacks the office"
            );
            assert_eq!(
                body.contains(&private.to_string()),
                sees_private,
                "{who}: {path}, the private space"
            );
        }
        if who != "bob" {
            for path in [
                format!("/ui/move/{doc}"),
                format!("/ui/derive/{doc}?to=ticket"),
            ] {
                let body = text(client, &app, &path).await;
                assert!(
                    body.contains(&office.to_string()),
                    "{who}: {path} lacks the office"
                );
                assert!(
                    body.contains(&private.to_string()),
                    "{who}: {path} lacks the private space"
                );
            }
        }
    }

    // Workflow overrides are set on places: the system spaces have no such dialog, not
    // even for the master, who administers everything.
    for id in [directory, direct, gone] {
        let res = master
            .get(app.url(&format!("/ui/space-workflows/{id}")))
            .send()
            .await
            .unwrap();
        assert_eq!(res.status(), 404, "workflow overrides of {id}");
    }
    let res = master
        .get(app.url(&format!("/ui/space-workflows/{office}")))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    app.stop().await;
}
