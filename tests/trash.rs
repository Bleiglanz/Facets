//! The trash covers channels, tickets, files and views; a channel comes back with its
//! messages. The activity list names the new kinds of events.

mod common;

use common::*;
use reqwest::Method;
use serde_json::{Value, json};
use uuid::Uuid;

async fn say(app: &TestApp, c: &reqwest::Client, container: Uuid, s: &str) -> Uuid {
    let content = json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": s}]}]});
    let r = c
        .post(app.url(&format!("/ui/messages/{container}")))
        .json(&json!({ "content": content }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    let html = r.text().await.unwrap();
    let at = html.find("data-id=\"").unwrap() + 9;
    html[at..at + 36].parse().unwrap()
}

async fn post(app: &TestApp, c: &reqwest::Client, path: &str) -> u16 {
    c.post(app.url(path))
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

/// The entries of the trash page: (title, the line under it), newest first.
fn entries(html: &str) -> Vec<(String, String)> {
    html.split("<li class=\"item-row\"")
        .skip(1)
        .map(|li| {
            let inner = |class: &str| {
                let at = li.find(class).unwrap() + class.len() + 2;
                li[at..].split("</span>").next().unwrap().to_string()
            };
            (
                inner("item-row__title"),
                inner("item-row__sub")
                    .split(" · ")
                    .next()
                    .unwrap()
                    .to_string(),
            )
        })
        .collect()
}

#[tokio::test]
async fn channels_tickets_files_and_views_go_to_the_trash_and_come_back() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let home = home(&app).await;
    // A space of Ada's own: Bob may read and write nothing in it.
    let space = create_node(&app, &ada, home, "space").await;
    rename(&app, &ada, space, "Lab").await;
    app.restrict(ada_id, space).await;

    let channel = create_node(&app, &ada, space, "channel").await;
    rename(&app, &ada, channel, "experiments").await;
    let first = say(&app, &ada, channel, "Mix the two liquids").await;
    let gone = say(&app, &ada, channel, "Do not write this down").await;
    say(&app, &ada, first, "Done, it is purple").await;
    let r = ada
        .post(app.url("/ui/tickets"))
        .form(&[
            ("container", space.to_string()),
            ("title", "Buy goggles".to_string()),
        ])
        .send()
        .await
        .unwrap();
    let ticket: Uuid = r.json::<Value>().await.unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let doc = create_node(&app, &ada, space, "document").await;
    rename(&app, &ada, doc, "Protocol").await;
    let part = reqwest::multipart::Part::bytes(b"1,2,3".to_vec())
        .file_name("results.csv")
        .mime_str("text/csv")
        .unwrap();
    let r = ada
        .post(app.url(&format!("/ui/files/{doc}")))
        .multipart(reqwest::multipart::Form::new().part("file", part))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    let file: Uuid = r.json::<Value>().await.unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let table = create_node(&app, &ada, space, "datatable").await;
    rename(&app, &ada, table, "Samples").await;
    let (s, v) = api_send(
        &app,
        &ada,
        Method::POST,
        "/ui/views",
        json!({"source": table, "name": "By colour", "renderer": "chart"}),
    )
    .await;
    assert_eq!(s, 201, "{v}");
    let view: Uuid = v["id"].as_str().unwrap().parse().unwrap();

    // A message deleted on its own is gone for good: it never shows in the trash.
    assert!(post(&app, &ada, &format!("/ui/messages/{gone}/delete")).await < 300);
    let (_, trash) = get_text(&app, &ada, "/trash").await;
    assert!(trash.contains("Trash is empty"), "{:?}", entries(&trash));

    for id in [channel, ticket, file, view] {
        assert!(
            post(&app, &ada, &format!("/ui/nodes/{id}/delete")).await < 300,
            "{id}"
        );
    }
    // Each is listed once, by its name, with what it is and where it was.
    let (_, trash) = get_text(&app, &ada, "/trash").await;
    assert_eq!(
        entries(&trash),
        vec![
            ("By colour".to_string(), "View in Samples".to_string()),
            ("results.csv".to_string(), "File in Protocol".to_string()),
            ("T-1 Buy goggles".to_string(), "Ticket in Lab".to_string()),
            ("experiments".to_string(), "Channel in Lab".to_string()),
        ],
        "the channel's messages are not listed"
    );
    // While deleted they are nowhere else.
    assert_eq!(get_text(&app, &ada, &format!("/c/{channel}")).await.0, 404);
    assert_eq!(get_text(&app, &ada, &format!("/k/{ticket}")).await.0, 404);
    assert_eq!(get_text(&app, &ada, &format!("/f/{file}")).await.0, 404);
    assert_eq!(get_text(&app, &ada, &format!("/m/{first}")).await.0, 404);
    let (_, page) = get_text(&app, &ada, &format!("/t/{table}")).await;
    assert!(!page.contains("By colour"));
    // Someone without rights sees none of it and cannot restore it.
    let (_, other) = get_text(&app, &bob, "/trash").await;
    assert!(other.contains("Trash is empty"));
    assert!(post(&app, &bob, &format!("/ui/nodes/{channel}/restore")).await >= 400);

    // Restoring brings each back; the channel with its messages and the thread, but not
    // the message that was deleted before.
    for id in [channel, ticket, file, view] {
        assert_eq!(
            post(&app, &ada, &format!("/ui/nodes/{id}/restore")).await,
            200,
            "{id}"
        );
    }
    let (_, trash) = get_text(&app, &ada, "/trash").await;
    assert!(trash.contains("Trash is empty"));
    let (s, list) = get_text(&app, &ada, &format!("/ui/messages/{channel}")).await;
    assert_eq!(s, 200);
    assert!(
        list.contains("Mix the two liquids") && list.contains("1 reply"),
        "{list}"
    );
    assert!(!list.contains("Do not write this down"));
    let (_, thread) = get_text(&app, &ada, &format!("/ui/messages/{first}")).await;
    assert!(thread.contains("Done, it is purple"));
    assert_eq!(get_text(&app, &ada, &format!("/k/{ticket}")).await.0, 200);
    assert_eq!(get_text(&app, &ada, &format!("/f/{file}")).await.0, 200);
    let (_, page) = get_text(&app, &ada, &format!("/t/{table}")).await;
    assert!(page.contains("By colour"));
    app.stop().await;
}

#[tokio::test]
async fn the_activity_list_names_comments_assignments_and_derived_objects() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let home = home(&app).await;

    let r = ada
        .post(app.url("/ui/tickets"))
        .form(&[
            ("container", home.to_string()),
            ("title", "Fix the door".to_string()),
        ])
        .send()
        .await
        .unwrap();
    let ticket: Uuid = r.json::<Value>().await.unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let (_, schema) = api_get(&app, &ada, &format!("/api/tables/{home}/schema")).await;
    let assignee = schema["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == "Assignee")
        .unwrap()["id"]
        .as_i64()
        .unwrap()
        .to_string();
    let row = format!("/api/tables/{home}/rows/{ticket}");
    assert_eq!(
        api_send(&app, &ada, Method::PATCH, &row, json!({&assignee: bob_id}))
            .await
            .0,
        200
    );
    say(&app, &bob, ticket, "It squeaks").await;
    let r = bob
        .post(app.url(&format!("/ui/derive/{ticket}")))
        .form(&[
            ("to", "document".to_string()),
            ("container", home.to_string()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    let (s, v) = api_send(&app, &ada, Method::PATCH, &row, json!({&assignee: null})).await;
    assert_eq!(s, 200, "{v}");
    let r = ada
        .post(app.url(&format!("/ui/nodes/{ticket}/state")))
        .form(&[("state", "in progress")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);

    let (s, html) = get_text(&app, &ada, &format!("/ui/activity/{ticket}")).await;
    assert_eq!(s, 200);
    let order: Vec<usize> = [
        "set state to in progress",
        "removed the assignee",
        "made a document from this",
        "posted a comment",
        "assigned to bob",
        "created this",
    ]
    .iter()
    .map(|words| {
        html.find(words)
            .unwrap_or_else(|| panic!("“{words}” in {html}"))
    })
    .collect();
    assert!(
        order.windows(2).all(|w| w[0] < w[1]),
        "newest first: {order:?}"
    );
    assert_eq!(html.matches("posted a comment").count(), 1);
    assert!(!html.contains(">derive<") && !html.contains(">set<"));

    // A document says the same about its comments and what was made from it.
    let doc = create_node(&app, &ada, home, "document").await;
    say(&app, &bob, doc, "Looks good").await;
    let r = ada
        .post(app.url(&format!("/ui/derive/{doc}")))
        .form(&[
            ("to", "ticket".to_string()),
            ("container", home.to_string()),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    let (_, html) = get_text(&app, &ada, &format!("/ui/activity/{doc}")).await;
    assert!(
        html.contains("posted a comment") && html.contains("made a ticket from this"),
        "{html}"
    );
    app.stop().await;
}
