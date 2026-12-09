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

/// Implementation3.md section 2, item 9: restore from the trash for each kind of object.
/// What was inside comes back with it: the pages of a space, the rows of a table, the
/// comments of a document, the messages and threads of a channel.
#[tokio::test]
async fn every_kind_comes_back_from_the_trash_with_what_was_inside() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let home = home(&app).await;
    let root = create_node(&app, &ada, home, "space").await;
    rename(&app, &ada, root, "Workshop").await;
    app.restrict(ada_id, root).await;

    // One of each kind, each with something inside.
    let space = create_node(&app, &ada, root, "space").await;
    rename(&app, &ada, space, "Bench").await;
    let inner_doc = create_node(&app, &ada, space, "document").await;
    rename(&app, &ada, inner_doc, "Bench rules").await;
    let inner_channel = create_node(&app, &ada, space, "channel").await;
    rename(&app, &ada, inner_channel, "bench-talk").await;
    say(&app, &ada, inner_channel, "Who has the small drill").await;

    let doc = create_node(&app, &ada, root, "document").await;
    rename(&app, &ada, doc, "Safety").await;
    let comment = say(&app, &ada, doc, "Add a line about gloves").await;

    let table = create_node(&app, &ada, root, "datatable").await;
    rename(&app, &ada, table, "Tools").await;
    let mut rows = Vec::new();
    for _ in 0..3 {
        let (s, v) = api_send(
            &app,
            &ada,
            Method::POST,
            &format!("/api/tables/{table}/rows"),
            json!({}),
        )
        .await;
        assert_eq!(s, 201, "{v}");
        rows.push(v["id"].as_str().unwrap().parse::<Uuid>().unwrap());
    }
    let (s, v) = api_send(
        &app,
        &ada,
        Method::POST,
        "/ui/views",
        json!({"source": table, "name": "As cards", "renderer": "board"}),
    )
    .await;
    assert_eq!(s, 201, "{v}");
    let row = rows[0];

    let channel = create_node(&app, &ada, root, "channel").await;
    rename(&app, &ada, channel, "general").await;
    let first = say(&app, &ada, channel, "The saw is back").await;
    say(&app, &ada, first, "Finally").await;
    say(&app, &ada, channel, "And sharpened").await;

    let r = ada
        .post(app.url("/ui/tickets"))
        .form(&[
            ("container", root.to_string()),
            ("title", "Oil the vice".to_string()),
        ])
        .send()
        .await
        .unwrap();
    let ticket: Uuid = r.json::<Value>().await.unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let ticket_comment = say(&app, &ada, ticket, "Use the light oil").await;

    let part = reqwest::multipart::Part::bytes(b"drawing".to_vec())
        .file_name("vice.txt")
        .mime_str("text/plain")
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

    let row_count = |v: &Value| v["data"].as_array().map(|a| a.len()).unwrap_or(0);
    let (_, before) = api_get(&app, &ada, &format!("/api/tables/{table}/rows")).await;
    assert_eq!(row_count(&before), 3);

    // --- A row: deleted alone, it leaves the table; restored, it is back in it.
    assert!(post(&app, &ada, &format!("/ui/nodes/{row}/delete")).await < 300);
    let (_, page) = api_get(&app, &ada, &format!("/api/tables/{table}/rows")).await;
    assert_eq!(row_count(&page), 2);
    assert_eq!(
        get_text(&app, &ada, &format!("/t/{table}/r/{row}")).await.0,
        404
    );
    let (_, trash) = get_text(&app, &ada, "/trash").await;
    assert_eq!(entries(&trash).len(), 1, "{:?}", entries(&trash));
    assert!(
        entries(&trash)[0].1.starts_with("Row in Tools"),
        "{:?}",
        entries(&trash)
    );
    assert_eq!(
        post(&app, &ada, &format!("/ui/nodes/{row}/restore")).await,
        200
    );
    let (_, page) = api_get(&app, &ada, &format!("/api/tables/{table}/rows")).await;
    assert_eq!(row_count(&page), 3);
    assert_eq!(
        get_text(&app, &ada, &format!("/t/{table}/r/{row}")).await.0,
        200
    );

    // --- Every other kind, one after the other: gone while deleted, listed once in the
    // trash, back after the restore together with what was inside.
    struct Case {
        what: &'static str,
        id: Uuid,
        listed: (&'static str, &'static str),
        /// Pages that exist exactly while the object is not deleted.
        pages: Vec<String>,
        /// (path, text) that the path shows while the object is not deleted.
        shows: Vec<(String, &'static str)>,
    }
    let cases = vec![
        Case {
            what: "space",
            id: space,
            listed: ("Bench", "Space in Workshop"),
            pages: vec![
                format!("/s/{space}"),
                format!("/d/{inner_doc}"),
                format!("/c/{inner_channel}"),
            ],
            shows: vec![
                (format!("/s/{space}"), "Bench rules"),
                (
                    format!("/ui/messages/{inner_channel}"),
                    "Who has the small drill",
                ),
                (format!("/ui/tree/{root}"), "Bench"),
            ],
        },
        Case {
            what: "document",
            id: doc,
            listed: ("Safety", "Document in Workshop"),
            pages: vec![
                format!("/d/{doc}"),
                format!("/m/{comment}"),
                format!("/f/{file}"),
            ],
            shows: vec![
                (format!("/ui/messages/{doc}"), "Add a line about gloves"),
                (format!("/ui/files/{doc}"), "vice.txt"),
            ],
        },
        Case {
            what: "table",
            id: table,
            listed: ("Tools", "Table in Workshop"),
            pages: vec![
                format!("/t/{table}"),
                format!("/t/{table}/r/{}", rows[1]),
                format!("/api/tables/{table}/rows"),
            ],
            shows: vec![(format!("/t/{table}"), "As cards")],
        },
        Case {
            what: "channel",
            id: channel,
            listed: ("general", "Channel in Workshop"),
            pages: vec![format!("/c/{channel}"), format!("/m/{first}")],
            shows: vec![
                (format!("/ui/messages/{channel}"), "The saw is back"),
                (format!("/ui/messages/{channel}"), "And sharpened"),
                (format!("/ui/messages/{channel}"), "1 reply"),
                (format!("/ui/messages/{first}"), "Finally"),
            ],
        },
        Case {
            what: "ticket",
            id: ticket,
            listed: ("T-1 Oil the vice", "Ticket in Workshop"),
            pages: vec![format!("/k/{ticket}"), format!("/m/{ticket_comment}")],
            shows: vec![(format!("/ui/messages/{ticket}"), "Use the light oil")],
        },
        Case {
            what: "file",
            id: file,
            listed: ("vice.txt", "File in Safety"),
            pages: vec![format!("/f/{file}"), format!("/f/{file}/page")],
            shows: vec![(format!("/ui/files/{doc}"), "vice.txt")],
        },
    ];
    // A page, or (the permanent link of a message) the way to its page.
    let alive = |status: reqwest::StatusCode| status == 200 || status == 303;
    for case in &cases {
        let what = case.what;
        for p in &case.pages {
            assert!(alive(get_text(&app, &ada, p).await.0), "{what}: {p} before");
        }
        for (p, text) in &case.shows {
            assert!(
                get_text(&app, &ada, p).await.1.contains(text),
                "{what}: {p} shows {text} before"
            );
        }
        assert!(
            post(&app, &ada, &format!("/ui/nodes/{}/delete", case.id)).await < 300,
            "{what}"
        );
        for p in &case.pages {
            assert_eq!(
                get_text(&app, &ada, p).await.0,
                404,
                "{what}: {p} while deleted"
            );
        }
        for (p, text) in &case.shows {
            // The file list of the document and the tree of the space stay; the entry goes.
            let (_, body) = get_text(&app, &ada, p).await;
            assert!(!body.contains(text), "{what}: {p} still shows {text}");
        }
        let (_, trash) = get_text(&app, &ada, "/trash").await;
        assert_eq!(
            entries(&trash),
            vec![(case.listed.0.to_string(), case.listed.1.to_string())],
            "{what}: listed once, without what is inside"
        );
        // Not for someone without rights.
        assert!(
            get_text(&app, &bob, "/trash")
                .await
                .1
                .contains("Trash is empty")
        );
        assert!(
            post(&app, &bob, &format!("/ui/nodes/{}/restore", case.id)).await >= 400,
            "{what}"
        );

        assert_eq!(
            post(&app, &ada, &format!("/ui/nodes/{}/restore", case.id)).await,
            200,
            "{what}"
        );
        assert!(
            get_text(&app, &ada, "/trash")
                .await
                .1
                .contains("Trash is empty"),
            "{what}"
        );
        for p in &case.pages {
            assert!(
                alive(get_text(&app, &ada, p).await.0),
                "{what}: {p} after the restore"
            );
        }
        for (p, text) in &case.shows {
            assert!(
                get_text(&app, &ada, p).await.1.contains(text),
                "{what}: {p} shows {text} again"
            );
        }
    }
    // The rows of the table are all back, and it can be worked with.
    let (_, page) = api_get(&app, &ada, &format!("/api/tables/{table}/rows")).await;
    assert_eq!(row_count(&page), 3);
    say(&app, &ada, channel, "Written after the restore").await;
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
