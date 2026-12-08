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

async fn say(app: &TestApp, c: &reqwest::Client, container: Uuid, s: &str) -> Uuid {
    let content = serde_json::json!({"type": "doc", "content": [{"type": "paragraph", "content": [{"type": "text", "text": s}]}]});
    let r = c
        .post(app.url(&format!("/ui/messages/{container}")))
        .json(&serde_json::json!({ "content": content }))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    let html = r.text().await.unwrap();
    let at = html.find("data-id=\"").unwrap() + 9;
    html[at..at + 36].parse().unwrap()
}

/// The ids of the hits of a search page or palette, in order, with their kind.
fn hits(html: &str) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for part in html.split("<a class=\"").skip(1) {
        if !(part.starts_with("item-row item-row--hover search-hit")
            || part.starts_with("palette__item\" role=\"option\" id=\"palette-opt-"))
        {
            continue;
        }
        let tag = &part[..part.find('>').unwrap()];
        let Some(f) = tag.find("data-facet=\"") else {
            continue;
        };
        let facet = tag[f + 12..].split('"').next().unwrap().to_string();
        let h = tag.find("href=\"").unwrap() + 6;
        out.push((facet, tag[h..].split('"').next().unwrap().to_string()));
    }
    out
}

#[tokio::test]
async fn search_covers_tickets_messages_channels_and_files_with_a_type_filter() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let home = home(&app).await;

    // A channel, messages (one in a thread), a ticket with a description, a file, a document.
    let channel = create_node(&app, &ada, home, "channel").await;
    rename(&app, &ada, channel, "walrus-watch").await;
    let m1 = say(&app, &ada, channel, "The walrus has left the building").await;
    let reply = say(&app, &ada, m1, "Which walrus exactly").await;
    let doc: Uuid = {
        let mut tx = facets::db::begin_as(&app.pool, ada_id).await.unwrap();
        let id: Uuid = sqlx::query_scalar(
            "select document_create($1, 'Walrus care', 'Feed the walrus twice a day.')",
        )
        .bind(home)
        .fetch_one(&mut *tx)
        .await
        .unwrap();
        tx.commit().await.unwrap();
        id
    };
    // A ticket made from the document carries its text as the description.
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
    let ticket: Uuid = r.json::<serde_json::Value>().await.unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    let part = reqwest::multipart::Part::bytes(b"tusks".to_vec())
        .file_name("walrus-photo.txt")
        .mime_str("text/plain")
        .unwrap();
    let r = ada
        .post(app.url(&format!("/ui/files/{doc}")))
        .multipart(reqwest::multipart::Form::new().part("file", part))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    let file: Uuid = r.json::<serde_json::Value>().await.unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    // One word finds all of them; titles come before text.
    let (_, html) = get_text(&app, &bob, "/search?q=walrus").await;
    let found = hits(&html);
    let urls: Vec<&str> = found.iter().map(|h| h.1.as_str()).collect();
    for url in [
        format!("/c/{channel}"),
        format!("/d/{doc}"),
        format!("/k/{ticket}"),
        format!("/f/{file}/page"),
        format!("/m/{m1}"),
        format!("/m/{reply}"),
    ] {
        assert!(urls.contains(&url.as_str()), "{url} in {urls:?}");
    }
    assert_eq!(found.len(), 6);
    let first_text = found.iter().position(|h| h.0 == "message").unwrap();
    assert_eq!(
        first_text, 4,
        "what matches by title comes first: {found:?}"
    );
    assert!(html.contains("<mark>walrus</mark> has left the building") && html.contains("ada: "));
    assert!(
        html.contains("walrus-watch"),
        "a message says where it was posted"
    );
    assert_eq!(
        html.matches("Feed the <mark>walrus</mark> twice").count(),
        2,
        "the text of the document and the description of the ticket"
    );

    // The type filter narrows it, in the page and in the palette.
    for (kind, expect) in [
        ("message", vec![format!("/m/{m1}"), format!("/m/{reply}")]),
        ("ticket", vec![format!("/k/{ticket}")]),
        ("channel", vec![format!("/c/{channel}")]),
        ("file", vec![format!("/f/{file}/page")]),
        ("document", vec![format!("/d/{doc}")]),
        ("datatable", vec![]),
    ] {
        for path in ["/search", "/ui/palette"] {
            let (_, html) = get_text(&app, &bob, &format!("{path}?q=walrus&type={kind}")).await;
            let mut got: Vec<String> = hits(&html).into_iter().map(|h| h.1).collect();
            got.sort();
            let mut want = expect.clone();
            want.sort();
            assert_eq!(got, want, "{path} {kind}");
        }
    }
    let (_, html) = get_text(&app, &bob, "/search?q=walrus&type=ticket").await;
    assert!(
        html.contains("data-type=\"ticket\" aria-current=\"true\"")
            && html.contains("name=\"type\" value=\"ticket\"")
    );
    // An unknown filter is no filter.
    let (_, html) = get_text(&app, &bob, "/search?q=walrus&type=nonsense%27").await;
    assert_eq!(hits(&html).len(), 6);

    // Tickets by number and by title; the title shows the number.
    for q in ["T-1", "t-1", "1"] {
        let (_, html) = get_text(&app, &bob, &format!("/ui/palette?q={q}")).await;
        assert_eq!(
            hits(&html).first(),
            Some(&("ticket".to_string(), format!("/k/{ticket}"))),
            "{q}"
        );
        assert!(html.contains("T-1 Walrus care"));
    }
    let (_, html) = get_text(&app, &bob, "/ui/palette?q=T-2").await;
    assert!(html.contains("No results"));
    // A message's address leads to its channel, at the message; a reply opens its thread.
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
        .get(app.url(&format!("/m/{reply}")))
        .send()
        .await
        .unwrap();
    assert_eq!(
        location(&r),
        format!("/c/{channel}?at={m1}&thread={m1}#m-{reply}")
    );

    // Rights: what Bob cannot read is not found, by any route.
    let private = create_node(&app, &ada, home, "space").await;
    app.restrict(ada_id, private).await;
    let hidden = create_node(&app, &ada, private, "channel").await;
    rename(&app, &ada, hidden, "walrus-secrets").await;
    let secret = say(&app, &ada, hidden, "The walrus is an impostor").await;
    let r = ada
        .post(app.url("/ui/tickets"))
        .form(&[
            ("container", private.to_string()),
            ("title", "Unmask the walrus".to_string()),
        ])
        .send()
        .await
        .unwrap();
    let hidden_ticket = r.json::<serde_json::Value>().await.unwrap()["id"]
        .as_str()
        .unwrap()
        .to_string();
    for path in [
        "/search?q=walrus",
        "/ui/palette?q=walrus",
        "/search?q=walrus&type=message",
        "/search?q=impostor",
        "/ui/palette?q=T-2",
        "/search?q=unmask",
        "/ui/palette?q=secrets&type=channel",
    ] {
        let (_, html) = get_text(&app, &bob, path).await;
        for id in [
            hidden.to_string(),
            secret.to_string(),
            hidden_ticket.clone(),
        ] {
            assert!(!html.contains(&id), "{path} leaked {id}");
        }
        assert!(
            !html.contains("an impostor") && !html.contains("Unmask"),
            "{path}"
        );
    }
    let (_, html) = get_text(&app, &ada, "/search?q=impostor").await;
    assert_eq!(
        hits(&html),
        vec![("message".to_string(), format!("/m/{secret}"))]
    );
    let (_, html) = get_text(&app, &ada, "/ui/palette?q=T-2").await;
    assert!(html.contains("T-2 Unmask the walrus"));

    // Deleted things are not found.
    let r = ada
        .post(app.url(&format!("/ui/messages/{m1}/delete")))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success());
    let r = ada
        .post(app.url(&format!("/ui/nodes/{ticket}/delete")))
        .send()
        .await
        .unwrap();
    assert!(r.status().is_success(), "{}", r.status());
    let (_, html) = get_text(&app, &bob, "/search?q=walrus").await;
    let urls: Vec<String> = hits(&html).into_iter().map(|h| h.1).collect();
    assert!(
        !urls.contains(&format!("/m/{m1}"))
            && !urls.contains(&format!("/m/{reply}"))
            && !urls.contains(&format!("/k/{ticket}")),
        "{urls:?}"
    );
    app.stop().await;
}
