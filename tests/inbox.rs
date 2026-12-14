//! Notifications and the inbox: each kind reaches the right people, never the actor and
//! never someone who cannot read the object; they are announced on the event stream of
//! their owner alone; the inbox lists, opens and clears them.

mod common;

use common::*;
use futures::StreamExt;
use reqwest::Method;
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

/// A message of one paragraph that mentions the given people after its text.
fn content(s: &str, mentions: &[Uuid]) -> Value {
    let mut inline = vec![json!({"type": "text", "text": s})];
    for m in mentions {
        inline.push(json!({"type": "mention", "attrs": {"id": m}}));
    }
    json!({"type": "doc", "content": [{"type": "paragraph", "content": inline}]})
}

async fn say(
    app: &TestApp,
    c: &reqwest::Client,
    container: Uuid,
    s: &str,
    mentions: &[Uuid],
) -> Uuid {
    let r = c
        .post(app.url(&format!("/ui/messages/{container}")))
        .json(&json!({ "content": content(s, mentions) }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    let html = r.text().await.unwrap();
    let at = html.find("data-id=\"").unwrap() + 9;
    html[at..at + 36].parse().unwrap()
}

/// Everything in the notification table, as (who, kind, object, id), oldest first.
async fn all(app: &TestApp) -> Vec<(Uuid, String, Uuid, i64)> {
    let mut owner = app.owner().await;
    sqlx::query_as("select principal_id, kind, object_id, id from notification order by id")
        .fetch_all(&mut owner)
        .await
        .unwrap()
}

/// Who was told about `object`, and how: sorted (who, kind) pairs.
async fn told(app: &TestApp, object: Uuid) -> Vec<(Uuid, String)> {
    let mut v: Vec<_> = all(app)
        .await
        .into_iter()
        .filter(|n| n.2 == object)
        .map(|n| (n.0, n.1))
        .collect();
    v.sort();
    v
}

fn pairs(mut v: Vec<(Uuid, &str)>) -> Vec<(Uuid, String)> {
    v.sort();
    v.into_iter().map(|(a, b)| (a, b.to_string())).collect()
}

async fn badge(app: &TestApp, c: &reqwest::Client) -> i64 {
    api_get(app, c, "/ui/unread").await.1["inbox"]
        .as_i64()
        .unwrap()
}

async fn listen(res: reqwest::Response, max: Duration) -> String {
    let mut stream = res.bytes_stream();
    let mut got = String::new();
    let deadline = tokio::time::Instant::now() + max;
    while tokio::time::Instant::now() < deadline {
        if let Ok(Some(Ok(chunk))) =
            tokio::time::timeout(Duration::from_millis(300), stream.next()).await
        {
            got.push_str(&String::from_utf8_lossy(&chunk));
        }
    }
    got
}

#[tokio::test]
async fn each_kind_of_notification_reaches_the_right_people() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let cy_id = app.create_user("cy", "cy-password-12").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let cy = app.login("cy", "cy-password-12").await;
    let home = home(&app).await;
    let everyone = app
        .as_master::<Uuid>(
            "select object_id from principal where name = 'everyone'",
            &[],
        )
        .await;
    let channel = create_node(&app, &ada, home, "channel").await;
    rename(&app, &ada, channel, "printers").await;

    // A top-level message notifies nobody; a mention notifies the mentioned, not the author.
    let plain = say(&app, &ada, channel, "Good morning", &[]).await;
    assert_eq!(told(&app, plain).await, vec![]);
    let m1 = say(
        &app,
        &ada,
        channel,
        "Can you look at the printer",
        &[bob_id, ada_id],
    )
    .await;
    assert_eq!(told(&app, m1).await, pairs(vec![(bob_id, "mention")]));
    // A group mention notifies its members, without the author.
    let m2 = say(&app, &ada, channel, "Lunch", &[everyone]).await;
    assert_eq!(
        told(&app, m2).await,
        pairs(vec![(bob_id, "mention"), (cy_id, "mention")])
    );
    // Nobody is told about what they cannot read.
    let private = create_node(&app, &ada, home, "space").await;
    app.restrict(ada_id, private).await;
    let hidden = create_node(&app, &ada, private, "channel").await;
    let m3 = say(&app, &ada, hidden, "Secret plans", &[bob_id, everyone]).await;
    assert_eq!(told(&app, m3).await, vec![]);

    // Replies: the author of the message, then also those who replied earlier.
    let r1 = say(&app, &bob, m1, "On it", &[]).await;
    assert_eq!(told(&app, r1).await, pairs(vec![(ada_id, "reply")]));
    let r2 = say(&app, &cy, m1, "Me too", &[]).await;
    assert_eq!(
        told(&app, r2).await,
        pairs(vec![(ada_id, "reply"), (bob_id, "reply")])
    );
    // A comment tells the creator of what is commented on.
    let doc = create_node(&app, &ada, home, "document").await;
    rename(&app, &ada, doc, "Printer manual").await;
    let c1 = say(&app, &bob, doc, "Page two is missing", &[]).await;
    assert_eq!(told(&app, c1).await, pairs(vec![(ada_id, "reply")]));
    let own = say(&app, &ada, doc, "Noted", &[]).await;
    assert_eq!(
        told(&app, own).await,
        pairs(vec![(bob_id, "reply")]),
        "not the actor"
    );

    // Assignment tells the new assignee; state changes tell creator and assignee.
    let r = ada
        .post(app.url("/ui/tickets"))
        .form(&[
            ("container", home.to_string()),
            ("title", "Replace the toner".to_string()),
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
        .unwrap();
    let row = format!("/api/tables/{home}/rows/{ticket}");
    assert_eq!(
        api_send(
            &app,
            &ada,
            Method::PATCH,
            &row,
            json!({assignee.to_string(): ada_id})
        )
        .await
        .0,
        200
    );
    assert_eq!(
        told(&app, ticket).await,
        vec![],
        "assigning oneself tells nobody"
    );
    assert_eq!(
        api_send(
            &app,
            &ada,
            Method::PATCH,
            &row,
            json!({assignee.to_string(): bob_id})
        )
        .await
        .0,
        200
    );
    assert_eq!(told(&app, ticket).await, pairs(vec![(bob_id, "assigned")]));
    let state = |c: &reqwest::Client, s: &'static str| {
        let req = c
            .post(app.url(&format!("/ui/nodes/{ticket}/state")))
            .form(&[("state", s)]);
        async move { req.send().await.unwrap().status().as_u16() }
    };
    assert_eq!(state(&bob, "in progress").await, 200);
    assert_eq!(
        told(&app, ticket).await,
        pairs(vec![(ada_id, "state"), (bob_id, "assigned")]),
        "the creator, not the actor"
    );
    assert_eq!(state(&ada, "closed").await, 200);
    assert_eq!(
        told(&app, ticket).await,
        pairs(vec![
            (ada_id, "state"),
            (bob_id, "assigned"),
            (bob_id, "state")
        ])
    );
    // Cy was never the actor, creator or assignee of anything but a reply.
    assert_eq!(all(&app).await.iter().filter(|n| n.0 == cy_id).count(), 1);

    // The inbox: Bob's badge and list, with who did what, where, and the words.
    assert_eq!(badge(&app, &bob).await, 6);
    assert_eq!(badge(&app, &ada).await, 4);
    assert_eq!(badge(&app, &cy).await, 1);
    let (s, page) = get_text(&app, &bob, "/inbox").await;
    assert_eq!(s, 200);
    assert_eq!(page.matches("data-notification=").count(), 6);
    assert!(page.contains("6 unread notifications"));
    for words in [
        "mentioned you in",
        "printers",
        "Can you look at the printer",
        "replied in",
        "Me too",
        "commented on",
        "Printer manual",
        "assigned you",
        "T-1 Replace the toner",
        "changed the state of",
    ] {
        assert!(page.contains(words), "{words}");
    }
    assert!(!page.contains("Secret plans"));
    // Newest first.
    assert!(page.find("changed the state of").unwrap() < page.find("mentioned you in").unwrap());

    // Opening one marks it read and leads to its object.
    let mine: Vec<_> = all(&app)
        .await
        .into_iter()
        .filter(|n| n.0 == bob_id)
        .collect();
    let mention = mine.iter().find(|n| n.2 == m1).unwrap().3;
    let direct = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .cookie_store(true)
        .build()
        .unwrap();
    let r = direct
        .post(app.url("/login"))
        .header("origin", app.url(""))
        .form(&[
            ("username", "bob"),
            ("password", "bob-password-1"),
            ("next", "/"),
        ])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 303);
    let r = direct
        .get(app.url(&format!("/inbox/{mention}")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 303);
    assert_eq!(r.headers()["location"], format!("/m/{m1}"));
    // Following the link changes nothing (a GET has no effect); the page marks the
    // notification read with a request of its own.
    assert_eq!(badge(&app, &bob).await, 6);
    let read = format!("/ui/inbox/{mention}/read");
    let r = cy.post(app.url(&read)).send().await.unwrap();
    assert_eq!(r.status(), 404, "not Cy's notification");
    assert_eq!(badge(&app, &bob).await, 6);
    for _ in 0..2 {
        let r = bob.post(app.url(&read)).send().await.unwrap();
        assert_eq!(r.status(), 204);
    }
    assert_eq!(badge(&app, &bob).await, 5);
    let (_, page) = get_text(&app, &bob, "/ui/inbox").await;
    assert_eq!(page.matches("is-unread").count(), 5);
    assert_eq!(
        page.matches("data-notification=").count(),
        6,
        "read ones stay listed"
    );
    // Other people's notifications do not exist for Cy, nor for the master.
    let r = cy
        .get(app.url(&format!("/inbox/{}", mine[1].3)))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 404);
    app.set_master_password().await;
    let master = app.master().await;
    let (_, page) = get_text(&app, &master, "/inbox").await;
    assert!(
        page.contains("Nothing here yet"),
        "the master has an inbox of their own"
    );
    assert_eq!(badge(&app, &bob).await, 5);

    // What was deleted, or can no longer be read, leaves the inbox.
    let r = ada
        .post(app.url(&format!("/ui/messages/{m2}/delete")))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.status());
    assert_eq!(badge(&app, &bob).await, 4);
    assert_eq!(badge(&app, &cy).await, 0);
    app.restrict(ada_id, doc).await;
    assert_eq!(badge(&app, &bob).await, 3);
    let (_, page) = get_text(&app, &bob, "/ui/inbox").await;
    assert!(!page.contains("Printer manual") && !page.contains("Lunch"));

    // Mark all read.
    let r = bob
        .post(app.url("/ui/inbox/read-all"))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let page = r.text().await.unwrap();
    assert!(page.contains("Everything is read") && !page.contains("is-unread"));
    assert_eq!(badge(&app, &bob).await, 0);
    assert_eq!(badge(&app, &ada).await, 4, "only one's own");
    app.stop().await;
}

#[tokio::test]
async fn a_notification_is_announced_to_its_owner_alone() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    app.create_user("cy", "cy-password-12").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let cy = app.login("cy", "cy-password-12").await;
    let home = home(&app).await;
    let doc = create_node(&app, &ada, home, "document").await;

    let res = bob
        .get(app.url(&format!("/events?scope={bob_id}")))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let own = tokio::spawn(listen(res, Duration::from_secs(2)));
    let res = cy
        .get(app.url(&format!("/events?scope={bob_id}")))
        .send()
        .await
        .unwrap();
    let foreign = tokio::spawn(listen(res, Duration::from_secs(2)));
    tokio::time::sleep(Duration::from_millis(300)).await;
    // A comment on a document nobody listens to: only the notification can announce it.
    say(&app, &ada, doc, "Have a look", &[bob_id]).await;
    let got = own.await.unwrap();
    assert!(got.contains(&bob_id.to_string()), "{got}");
    let got = foreign.await.unwrap();
    assert!(!got.contains(&bob_id.to_string()), "{got}");

    // Reading is announced too, so that other tabs lower their badge.
    let res = bob
        .get(app.url(&format!("/events?scope={bob_id}")))
        .send()
        .await
        .unwrap();
    let own = tokio::spawn(listen(res, Duration::from_secs(2)));
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(
        bob.post(app.url("/ui/inbox/read-all"))
            .send()
            .await
            .unwrap()
            .status(),
        200
    );
    assert!(own.await.unwrap().contains(&bob_id.to_string()));
    app.stop().await;
}
