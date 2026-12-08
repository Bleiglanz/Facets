//! Channels, threads, direct messages and unread counts.

mod common;

use common::*;
use futures::StreamExt;
use serde_json::{Value, json};
use std::time::Duration;
use uuid::Uuid;

fn text(s: &str) -> Value {
    json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": s}]}]})
}

async fn post(app: &TestApp, c: &reqwest::Client, container: Uuid, s: &str) -> (u16, String) {
    let r = c
        .post(app.url(&format!("/ui/messages/{container}")))
        .json(&json!({ "content": text(s) }))
        .send()
        .await
        .unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

async fn say(app: &TestApp, c: &reqwest::Client, container: Uuid, s: &str) -> Uuid {
    let (status, html) = post(app, c, container, s).await;
    assert_eq!(status, 201, "{html}");
    let at = html.find("data-id=\"").unwrap() + 9;
    html[at..at + 36].parse().unwrap()
}

async fn open_dm(app: &TestApp, c: &reqwest::Client, other: Uuid) -> (u16, Value) {
    let r = c
        .post(app.url(&format!("/ui/dm/{other}")))
        .send()
        .await
        .unwrap();
    let s = r.status().as_u16();
    (s, r.json().await.unwrap_or(Value::Null))
}

async fn unread(app: &TestApp, c: &reqwest::Client, channel: Uuid) -> i64 {
    let (s, v) = api_get(app, c, "/ui/unread").await;
    assert_eq!(s, 200);
    v["channels"][channel.to_string()].as_i64().unwrap_or(0)
}

async fn status(app: &TestApp, c: &reqwest::Client, path: &str) -> u16 {
    get_text(app, c, path).await.0.as_u16()
}

/// Reads an event stream for a while and answers everything that arrived.
async fn listen(res: reqwest::Response, until: &str, max: Duration) -> String {
    let mut stream = res.bytes_stream();
    let mut got = String::new();
    let deadline = tokio::time::Instant::now() + max;
    while (until.is_empty() || !got.contains(until)) && tokio::time::Instant::now() < deadline {
        if let Ok(Some(Ok(chunk))) =
            tokio::time::timeout(Duration::from_millis(300), stream.next()).await
        {
            got.push_str(&String::from_utf8_lossy(&chunk));
        }
    }
    got
}

struct World {
    app: TestApp,
    ada: reqwest::Client,
    bob: reqwest::Client,
    cy: reqwest::Client,
    ada_id: Uuid,
    bob_id: Uuid,
    cy_id: Uuid,
    home: Uuid,
}

async fn world() -> World {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let cy_id = app.create_user("cy", "cy-password-12").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let cy = app.login("cy", "cy-password-12").await;
    let home = home(&app).await;
    World {
        app,
        ada,
        bob,
        cy,
        ada_id,
        bob_id,
        cy_id,
        home,
    }
}

#[tokio::test]
async fn a_channel_lives_in_a_space_and_shows_its_messages_and_threads() {
    let w = world().await;
    let app = &w.app;
    let ch = create_node(app, &w.ada, w.home, "channel").await;
    assert_eq!(rename(app, &w.ada, ch, "general").await, 200);

    // Channels are created in spaces only.
    let doc = create_node(app, &w.ada, w.home, "document").await;
    let r = w
        .ada
        .post(app.url("/ui/nodes"))
        .form(&[("container", doc.to_string()), ("facet", "channel".into())])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 422);

    // The page: name, topic, member count, the composer; the channel is in the sidebar.
    let r = w
        .ada
        .post(app.url(&format!("/ui/channels/{ch}/topic")))
        .form(&[("topic", "All  about\n the launch")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 204);
    let (s, page) = get_text(app, &w.bob, &format!("/c/{ch}")).await;
    assert_eq!(s, 200);
    assert!(
        page.contains("general") && page.contains("All about the launch"),
        "{page}"
    );
    assert!(
        page.contains("3 members"),
        "ada, bob and cy can read Home: {page}"
    );
    assert!(page.contains("data-composer"));
    assert!(page.contains("No messages yet."));
    let (_, tree) = get_text(app, &w.bob, &format!("/ui/tree/{}", w.home)).await;
    assert!(tree.contains(&format!("/c/{ch}")), "{tree}");
    assert_eq!(status(app, &w.bob, &format!("/d/{ch}")).await, 404);

    // Restricted to Ada and Bob (comment only): Cy loses it; Bob can post but not rename
    // or change the topic; the member count follows.
    app.restrict(w.ada_id, ch).await;
    let r = w
        .ada
        .post(app.url(&format!("/ui/share/{ch}/grant")))
        .form(&[("principal", w.bob_id.to_string()), ("rights", "3".into())])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(status(app, &w.cy, &format!("/c/{ch}")).await, 404);
    assert_eq!(status(app, &w.cy, &format!("/ui/messages/{ch}")).await, 404);
    assert_eq!(post(app, &w.cy, ch, "let me in").await.0, 404);
    assert_eq!(rename(app, &w.bob, ch, "bobs").await, 403);
    let r = w
        .bob
        .post(app.url(&format!("/ui/channels/{ch}/topic")))
        .form(&[("topic", "mine")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 403);
    let (_, page) = get_text(app, &w.bob, &format!("/c/{ch}")).await;
    assert!(page.contains("2 members"), "{page}");
    assert!(
        !page.contains("data-topic-input"),
        "a commenter cannot edit the topic"
    );

    // Messages and a thread.
    let first = say(app, &w.ada, ch, "standup at ten").await;
    let reply = say(app, &w.bob, first, "make it a quarter past").await;
    let (s, list) = get_text(app, &w.ada, &format!("/ui/messages/{ch}")).await;
    assert_eq!(s, 200);
    assert!(
        list.contains("standup at ten") && list.contains("1 reply"),
        "{list}"
    );
    assert!(
        !list.contains("quarter past"),
        "replies are not in the channel list"
    );
    assert!(list.contains("data-msg-action=\"thread\""));
    let (s, thread) = get_text(app, &w.ada, &format!("/ui/thread/{first}")).await;
    assert_eq!(s, 200);
    assert!(thread.contains("standup at ten") && thread.contains("quarter past"));
    assert!(thread.contains("data-composer"));
    // A reply has no thread of its own, and a thread is as private as its channel.
    assert_eq!(
        status(app, &w.ada, &format!("/ui/thread/{reply}")).await,
        404
    );
    assert_eq!(
        status(app, &w.cy, &format!("/ui/thread/{first}")).await,
        404
    );
    // Comments on a document have no thread panel.
    let comment = say(app, &w.ada, doc, "a comment").await;
    assert_eq!(
        status(app, &w.ada, &format!("/ui/thread/{comment}")).await,
        404
    );

    // The permanent address of a message opens the channel at it, a reply's its thread.
    let r = w
        .ada
        .get(app.url(&format!("/m/{first}")))
        .send()
        .await
        .unwrap();
    assert_eq!(location(&r), format!("/c/{ch}?at={first}#m-{first}"));
    let r = w
        .ada
        .get(app.url(&format!("/m/{reply}")))
        .send()
        .await
        .unwrap();
    assert_eq!(
        location(&r),
        format!("/c/{ch}?at={first}&thread={first}#m-{reply}")
    );

    // The page reaches back to a message that is older than the newest page.
    for i in 0..60 {
        say(app, &w.ada, ch, &format!("filler {i}")).await;
    }
    let (_, newest) = get_text(app, &w.ada, &format!("/c/{ch}")).await;
    assert!(!newest.contains("standup at ten"));
    let (_, at) = get_text(app, &w.ada, &format!("/c/{ch}?at={first}")).await;
    assert!(at.contains("standup at ten") && at.contains("filler 59"));

    // Deleting the first message takes its thread along.
    let r = w
        .ada
        .post(app.url(&format!("/ui/messages/{first}/delete")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 204);
    assert_eq!(
        status(app, &w.bob, &format!("/ui/message/{reply}")).await,
        404
    );
    w.app.stop().await;
}

#[tokio::test]
async fn a_direct_conversation_is_one_channel_for_exactly_two_people() {
    let w = world().await;
    let app = &w.app;

    // The same channel for both sides, whoever opens it.
    let (s, a) = open_dm(app, &w.ada, w.bob_id).await;
    assert_eq!(s, 200);
    let (s, b) = open_dm(app, &w.bob, w.ada_id).await;
    assert_eq!(s, 200);
    assert_eq!(a["id"], b["id"]);
    let dm: Uuid = a["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(a["url"], format!("/c/{dm}"));

    // Not with oneself, not with a group, not with nobody.
    assert_eq!(open_dm(app, &w.ada, w.ada_id).await.0, 422);
    assert_eq!(open_dm(app, &w.ada, Uuid::from_u128(42)).await.0, 404);
    let everyone: Uuid = app
        .as_master(
            "select object_id from principal where name = 'everyone'",
            &[],
        )
        .await;
    assert_eq!(open_dm(app, &w.ada, everyone).await.0, 404);

    // Both sides see it under the other's name, and can talk.
    let (_, side) = get_text(app, &w.ada, "/ui/dm").await;
    assert!(
        side.contains(&format!("/c/{dm}")) && side.contains("bob"),
        "{side}"
    );
    let (_, side) = get_text(app, &w.bob, "/ui/dm").await;
    assert!(side.contains(&format!("/c/{dm}")) && side.contains("ada"));
    let (s, page) = get_text(app, &w.bob, &format!("/c/{dm}")).await;
    assert_eq!(s, 200);
    assert!(page.contains("Only the two of you can read it"));
    assert!(
        !page.contains(&dm.to_string()[..8].to_uppercase()),
        "no pair key on the page"
    );
    let secret = say(app, &w.ada, dm, "the zeppelin lands at noon").await;
    say(app, &w.bob, dm, "understood").await;

    // A third user: 404 everywhere, nothing in the sidebar, the tree or the search.
    for path in [
        format!("/c/{dm}"),
        format!("/ui/messages/{dm}"),
        format!("/ui/message/{secret}"),
        format!("/ui/thread/{secret}"),
        format!("/m/{secret}"),
        format!("/ui/share/{dm}"),
    ] {
        assert_eq!(status(app, &w.cy, &path).await, 404, "{path}");
    }
    assert_eq!(post(app, &w.cy, dm, "hello?").await.0, 404);
    let r =
        w.cy.post(app.url(&format!("/ui/read/{dm}")))
            .send()
            .await
            .unwrap();
    assert_eq!(r.status().as_u16(), 404);
    let (_, side) = get_text(app, &w.cy, "/ui/dm").await;
    assert!(!side.contains(&dm.to_string()) && side.contains("No conversations yet"));
    let (_, tree) = get_text(app, &w.cy, "/ui/tree/root").await;
    assert!(
        !tree.contains(&dm.to_string()) && !tree.contains("Direct messages"),
        "{tree}"
    );
    for c in [&w.cy, &w.ada] {
        let (_, tree) = get_text(app, c, "/ui/tree/root").await;
        assert!(
            !tree.contains(&dm.to_string()),
            "a direct channel is not a tree node"
        );
    }
    for q in ["zeppelin", "understood", &w.ada_id.to_string()[..13]] {
        let (_, html) = get_text(app, &w.cy, &format!("/search?q={q}")).await;
        assert!(
            !html.contains(&dm.to_string()),
            "search leaked the conversation for {q}"
        );
        let (_, html) = get_text(app, &w.cy, &format!("/ui/palette?q={q}")).await;
        assert!(
            !html.contains(&dm.to_string()),
            "palette leaked the conversation for {q}"
        );
    }
    let (_, counts) = api_get(app, &w.cy, "/ui/unread").await;
    assert!(counts["channels"].get(dm.to_string()).is_none());
    let (_, mention) = api_get(app, &w.cy, "/ui/mention?q=:").await;
    assert!(!mention.to_string().contains(&dm.to_string()));

    // The third user's event stream stays silent about it, even when asked for.
    let res =
        w.cy.get(app.url(&format!(
            "/events?scope={dm}&scope={secret}&scope={}",
            w.home
        )))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    let listener = tokio::spawn(listen(res, "", Duration::from_secs(2)));
    tokio::time::sleep(Duration::from_millis(300)).await;
    let later = say(app, &w.bob, dm, "still secret").await;
    let got = listener.await.unwrap();
    assert!(!got.contains(&dm.to_string()), "{got}");
    assert!(!got.contains(&later.to_string()), "{got}");

    // A direct conversation cannot be renamed, moved, shared, deleted or given a topic.
    assert_ne!(rename(app, &w.ada, dm, "renamed").await, 200);
    let r = w
        .ada
        .post(app.url(&format!("/ui/channels/{dm}/topic")))
        .form(&[("topic", "x")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 403);
    let r = w
        .ada
        .post(app.url(&format!("/ui/nodes/{dm}/delete")))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_client_error(), "{}", r.status());
    let r = w
        .ada
        .post(app.url(&format!("/ui/nodes/{dm}/move")))
        .form(&[("container", w.home.to_string())])
        .send()
        .await
        .unwrap();
    assert!(r.status().is_client_error(), "{}", r.status());
    let r = w
        .ada
        .post(app.url(&format!("/ui/share/{dm}/grant")))
        .form(&[("principal", w.cy_id.to_string()), ("rights", "1".into())])
        .send()
        .await
        .unwrap();
    assert!(r.status().is_client_error(), "{}", r.status());
    assert_eq!(status(app, &w.cy, &format!("/c/{dm}")).await, 404);
    assert_eq!(status(app, &w.bob, &format!("/c/{dm}")).await, 200);
    w.app.stop().await;
}

#[tokio::test]
async fn unread_counts_rise_for_others_and_reading_clears_them() {
    let w = world().await;
    let app = &w.app;
    let ch = create_node(app, &w.ada, w.home, "channel").await;
    let read = |c: &reqwest::Client, id: Uuid| {
        let req = c.post(app.url(&format!("/ui/read/{id}")));
        async move { req.send().await.unwrap().status().as_u16() }
    };

    // Bob listens on his own id: a read marker set elsewhere reaches his other pages.
    let res = w
        .bob
        .get(app.url(&format!("/events?scope={}&scope={ch}", w.bob_id)))
        .send()
        .await
        .unwrap();
    let own = tokio::spawn(listen(res, "", Duration::from_secs(3)));
    // Cy asks for Bob's id as a scope: it is dropped, although principals are readable.
    let res =
        w.cy.get(app.url(&format!("/events?scope={}", w.bob_id)))
            .send()
            .await
            .unwrap();
    let foreign = tokio::spawn(listen(res, "", Duration::from_secs(3)));
    tokio::time::sleep(Duration::from_millis(300)).await;

    say(app, &w.ada, ch, "one").await;
    let second = say(app, &w.ada, ch, "two").await;
    // A reply in a thread is not a channel message.
    say(app, &w.ada, second, "a reply").await;
    assert_eq!(unread(app, &w.ada, ch).await, 0, "not for the author");
    assert_eq!(unread(app, &w.bob, ch).await, 2);
    assert_eq!(unread(app, &w.cy, ch).await, 2);

    // Bob's page shows where he stopped reading after he has read once.
    assert_eq!(read(&w.bob, ch).await, 204);
    assert_eq!(unread(app, &w.bob, ch).await, 0);
    assert_eq!(unread(app, &w.cy, ch).await, 2, "markers are per person");
    let (_, page) = get_text(app, &w.bob, &format!("/c/{ch}")).await;
    assert!(page.contains("data-last-read=\""), "{page}");

    say(app, &w.cy, ch, "three").await;
    assert_eq!(unread(app, &w.bob, ch).await, 1);
    assert_eq!(
        unread(app, &w.ada, ch).await,
        3 - 2,
        "only Cy's message is new for Ada"
    );
    assert_eq!(unread(app, &w.cy, ch).await, 2);

    // A deleted message no longer counts.
    let gone = say(app, &w.ada, ch, "four").await;
    assert_eq!(unread(app, &w.bob, ch).await, 2);
    let r = w
        .ada
        .post(app.url(&format!("/ui/messages/{gone}/delete")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 204);
    assert_eq!(unread(app, &w.bob, ch).await, 1);

    // Direct messages count the same way.
    let (_, dm) = open_dm(app, &w.ada, w.bob_id).await;
    let dm: Uuid = dm["id"].as_str().unwrap().parse().unwrap();
    say(app, &w.ada, dm, "psst").await;
    assert_eq!(unread(app, &w.bob, dm).await, 1);
    assert_eq!(unread(app, &w.ada, dm).await, 0);
    assert_eq!(read(&w.bob, dm).await, 204);
    assert_eq!(unread(app, &w.bob, dm).await, 0);

    // Read markers are private: Bob's marker is not Cy's, and nobody reads another's.
    let mut owner = app.owner().await;
    let markers: i64 =
        sqlx::query_scalar("select count(*) from read_marker where principal_id = $1")
            .bind(w.bob_id)
            .fetch_one(&mut owner)
            .await
            .unwrap();
    assert_eq!(markers, 2);
    let seen: i64 = app.as_master("select count(*) from read_marker", &[]).await;
    assert_eq!(seen, 0, "not even the master sees other people's markers");

    // What arrived on the streams.
    let own = own.await.unwrap();
    assert!(
        own.contains(&format!("\"object\":\"{}\"", w.bob_id)),
        "{own}"
    );
    assert!(own.contains(&format!("\"container\":\"{ch}\"")), "{own}");
    let foreign = foreign.await.unwrap();
    assert!(!foreign.contains(&w.bob_id.to_string()), "{foreign}");
    w.app.stop().await;
}
