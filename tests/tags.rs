//! Tags: creating them, applying them to every kind of object, what two users with
//! different rights see, uniqueness within a space, the tag page, and deleting a tag.

mod common;

use common::*;
use reqwest::Method;
use reqwest::multipart::{Form, Part};
use serde_json::{Value, json};
use uuid::Uuid;

const SYSTEM: Uuid = Uuid::from_u128(0x00000000_0000_7000_8000_000000000001);
/// An id that names nothing.
const UNKNOWN: Uuid = Uuid::from_u128(0x01234567_89ab_7cde_8f01_23456789abcd);

/// One id from a statement run as `principal`.
async fn id_as(app: &TestApp, principal: Uuid, sql: &str, binds: &[Uuid]) -> Uuid {
    let mut tx = facets::db::begin_as(&app.pool, principal).await.unwrap();
    let mut q = sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_string()));
    for b in binds {
        q = q.bind(*b);
    }
    let id: Uuid = q.fetch_one(&mut *tx).await.unwrap();
    tx.commit().await.unwrap();
    id
}

struct World {
    app: TestApp,
    ada: reqwest::Client,
    bob: reqwest::Client,
    cy: reqwest::Client,
    ada_id: Uuid,
    /// A space: ada administers it, bob writes, cy reads.
    team: Uuid,
    /// A space only ada (and the master) reads.
    hidden: Uuid,
    doc: Uuid,
}

async fn world() -> World {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let cy_id = app.create_user("cy", "cy-password-12").await;
    let home = home(&app).await;
    let team = id_as(&app, SYSTEM, "select space_create('Team', $1)", &[home]).await;
    let hidden = id_as(&app, SYSTEM, "select space_create('Hidden', $1)", &[home]).await;
    for (space, grants) in [
        (team, vec![(ada_id, 15), (bob_id, 7), (cy_id, 1)]),
        (hidden, vec![(ada_id, 7)]),
    ] {
        app.restrict(SYSTEM, space).await;
        for (who, rights) in grants {
            app.exec_as(
                SYSTEM,
                &[(
                    &format!("select acl_grant($1, $2, {rights})"),
                    &[space, who],
                )],
            )
            .await;
        }
    }
    let doc = id_as(
        &app,
        ada_id,
        "select document_create($1, 'Plan', 'What we do next.')",
        &[team],
    )
    .await;
    World {
        ada: app.login("ada", "ada-password-1").await,
        bob: app.login("bob", "bob-password-1").await,
        cy: app.login("cy", "cy-password-12").await,
        app,
        ada_id,
        team,
        hidden,
        doc,
    }
}

async fn new_tag(
    w: &World,
    c: &reqwest::Client,
    space: Uuid,
    name: &str,
    color: &str,
) -> (u16, Value) {
    let (s, v) = api_send(
        &w.app,
        c,
        Method::POST,
        "/ui/tags",
        json!({ "space": space, "name": name, "color": color }),
    )
    .await;
    (s.as_u16(), v)
}

async fn tag(w: &World, c: &reqwest::Client, space: Uuid, name: &str) -> Uuid {
    let (s, v) = new_tag(w, c, space, name, "blue").await;
    assert_eq!(s, 200, "{v}");
    v["id"].as_str().unwrap().parse().unwrap()
}

/// Sets the tags of an object; answers the status and the tag line.
async fn set(w: &World, c: &reqwest::Client, obj: Uuid, tags: &[Uuid]) -> (u16, String) {
    let r = c
        .post(w.app.url(&format!("/ui/tags/of/{obj}")))
        .json(&json!({ "tags": tags }))
        .send()
        .await
        .unwrap();
    (r.status().as_u16(), r.text().await.unwrap())
}

/// The names on the tag chips of a piece of HTML, in order.
fn chips(html: &str) -> Vec<String> {
    html.split("title=\"Tag: ")
        .skip(1)
        .map(|rest| rest[..rest.find('"').unwrap()].to_string())
        .collect()
}

/// The tag line of an object as `c` sees it.
async fn line(w: &World, c: &reqwest::Client, obj: Uuid) -> Vec<String> {
    let (s, html) = get_text(&w.app, c, &format!("/ui/tags/line/{obj}")).await;
    assert_eq!(s, 200, "{html}");
    chips(&html)
}

#[tokio::test]
async fn a_tag_applies_to_every_kind_of_object_and_its_page_lists_them() {
    let w = world().await;
    let app = &w.app;

    // Created in a space, with a colour; the name is trimmed and loses its number sign.
    let (s, v) = new_tag(&w, &w.ada, w.team, " #urgent ", "red").await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(
        (v["name"].as_str(), v["color"].as_str()),
        (Some("urgent"), Some("red"))
    );
    let urgent: Uuid = v["id"].as_str().unwrap().parse().unwrap();
    // Names and colours that are not ones.
    for (name, color) in [("", "red"), ("a#b", "red"), ("x", "magenta")] {
        let (s, v) = new_tag(&w, &w.ada, w.team, name, color).await;
        assert!(s == 422 || s == 400, "{name:?} {color}: {s} {v}");
    }
    assert_eq!(
        new_tag(&w, &w.ada, w.team, &"x".repeat(51), "red").await.0,
        422
    );
    // Not in something that is not a space.
    assert_eq!(new_tag(&w, &w.ada, w.doc, "x", "red").await.0, 422);

    // One of each kind in the space.
    let ticket = id_as(
        app,
        w.ada_id,
        "select ticket_create($1, 'Fix the door')",
        &[w.team],
    )
    .await;
    let table = id_as(
        app,
        w.ada_id,
        "select datatable_create($1, 'Orders')",
        &[w.team],
    )
    .await;
    app.exec_as(
        w.ada_id,
        &[("select datatable_add_column($1, 'Name', 'text')", &[table])],
    )
    .await;
    let row = id_as(
        app,
        w.ada_id,
        "select row_create($1, '{\"Name\": \"Order 1\"}')",
        &[table],
    )
    .await;
    let channel = id_as(
        app,
        w.ada_id,
        "select channel_create($1, 'general')",
        &[w.team],
    )
    .await;
    let r = w
        .bob
        .post(app.url(&format!("/ui/messages/{channel}")))
        .json(
            &json!({"content": {"type": "doc", "content": [{"type": "paragraph",
              "content": [{"type": "text", "text": "The door is stuck again"}]}]}}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    let html = r.text().await.unwrap();
    let at = html.find("data-id=\"").unwrap() + 9;
    let message: Uuid = html[at..at + 36].parse().unwrap();
    let part = Part::bytes(b"hello".to_vec())
        .file_name("note.txt")
        .mime_str("text/plain")
        .unwrap();
    let r = w
        .ada
        .post(app.url(&format!("/ui/files/{}", w.doc)))
        .multipart(Form::new().part("file", part))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    let file: Uuid = r.json::<Value>().await.unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();

    for obj in [w.doc, ticket, row, channel, file, table, w.team] {
        let (s, html) = set(&w, &w.ada, obj, &[urgent]).await;
        assert_eq!(s, 200, "{obj}: {html}");
        assert_eq!(chips(&html), ["urgent"]);
        assert!(html.contains("data-tag-edit"), "the line keeps its button");
    }
    // A message is tagged by its author, not by someone else who administers the space.
    assert_eq!(set(&w, &w.ada, message, &[urgent]).await.0, 403);
    let (s, html) = set(&w, &w.bob, message, &[urgent]).await;
    assert_eq!(s, 200, "{html}");
    assert_eq!(chips(&html), ["urgent"]);
    assert!(
        !html.contains("data-tag-edit"),
        "a message is tagged from its toolbar"
    );
    // A tag carries no tags, and what does not exist is not found.
    assert_eq!(set(&w, &w.ada, urgent, &[urgent]).await.0, 422);
    assert_eq!(set(&w, &w.ada, UNKNOWN, &[urgent]).await.0, 404);
    assert_eq!(set(&w, &w.ada, w.doc, &[UNKNOWN, urgent]).await.0, 422);

    // Every page shows the chip under its title.
    for path in [
        format!("/d/{}", w.doc),
        format!("/k/{ticket}"),
        format!("/t/{table}"),
        format!("/t/{table}/r/{row}"),
        format!("/t/{table}/r/{row}?panel=1"),
        format!("/c/{channel}"),
        format!("/f/{file}/page"),
        format!("/s/{}", w.team),
        format!("/ui/message/{message}"),
    ] {
        let (s, html) = get_text(app, &w.ada, &path).await;
        assert_eq!(s, 200, "{path}");
        assert!(
            html.contains(&format!("href=\"/g/{urgent}\""))
                && chips(&html).contains(&"urgent".to_string()),
            "{path} does not show the tag"
        );
    }
    // The author's toolbar has the tag button; another reader's has not.
    let (_, html) = get_text(app, &w.bob, &format!("/ui/message/{message}")).await;
    assert!(html.contains("data-msg-action=\"tags\""));
    let (_, html) = get_text(app, &w.ada, &format!("/ui/message/{message}")).await;
    assert!(!html.contains("data-msg-action=\"tags\""));
    // Rows carry their tags in the API, for the grid.
    let (_, p) = api_get(app, &w.ada, &format!("/api/tables/{table}/rows")).await;
    assert_eq!(
        p["data"][0]["tags"],
        json!([{"id": urgent, "name": "urgent", "color": "red"}])
    );

    // The tag page: everything, grouped by kind.
    let (s, html) = get_text(app, &w.ada, &format!("/g/{urgent}")).await;
    assert_eq!(s, 200);
    for heading in [
        "Documents",
        "Tickets",
        "Rows",
        "Messages",
        "Files",
        "Tables",
        "Channels",
        "Spaces",
    ] {
        assert!(html.contains(&format!(">{heading}<")), "no group {heading}");
    }
    for (id, title) in [
        (w.doc, "Plan"),
        (ticket, "Fix the door"),
        (row, "Order 1"),
        (message, "The door is stuck again"),
        (file, "note.txt"),
        (channel, "general"),
    ] {
        assert!(html.contains(&id.to_string()), "{title} is not listed");
        assert!(html.contains(title), "{title} is not named");
    }
    assert!(
        html.contains(&format!("/t/{table}/r/{row}")),
        "a row opens in its table"
    );
    assert!(html.contains("8 objects"), "{html}");
    assert!(!html.contains("data-incomplete"));

    // The order of an object's tags is the order they were given in.
    let later = tag(&w, &w.ada, w.team, "later").await;
    assert_eq!(set(&w, &w.ada, w.doc, &[later, urgent, later]).await.0, 200);
    assert_eq!(line(&w, &w.ada, w.doc).await, ["later", "urgent"]);

    // The activity of the object says so, and the space lists its tags with their use.
    let (_, html) = get_text(app, &w.ada, &format!("/ui/activity/{}", w.doc)).await;
    assert!(html.contains("set the tags to later, urgent"), "{html}");
    let (_, html) = get_text(app, &w.ada, &format!("/s/{}?tab=tags", w.team)).await;
    assert!(
        html.contains("8 objects") && html.contains("1 object"),
        "{html}"
    );
    let tab = &html[html.find("data-space-tags").unwrap()..];
    assert!(
        tab.find(">later<").unwrap() < tab.find(">urgent<").unwrap(),
        "by name"
    );

    // Removing all of them.
    let (s, html) = set(&w, &w.ada, w.doc, &[]).await;
    assert_eq!(s, 200);
    assert!(chips(&html).is_empty() && html.contains("Add tag"));
    let (_, html) = get_text(app, &w.ada, &format!("/ui/activity/{}", w.doc)).await;
    assert!(html.contains("removed the tags"));
}

#[tokio::test]
async fn rights_decide_who_tags_and_a_hidden_tag_stays_hidden_and_survives() {
    let w = world().await;
    let app = &w.app;
    let urgent = tag(&w, &w.ada, w.team, "urgent").await;
    let secret = tag(&w, &w.ada, w.hidden, "secret").await;
    assert_eq!(set(&w, &w.ada, w.doc, &[secret, urgent]).await.0, 200);

    // A reader sees the tags, and neither creates nor applies one.
    assert_eq!(new_tag(&w, &w.cy, w.team, "mine", "red").await.0, 403);
    assert_eq!(set(&w, &w.cy, w.doc, &[]).await.0, 403);
    assert_eq!(
        get_text(app, &w.cy, &format!("/ui/tags/options?for={}", w.doc))
            .await
            .0,
        403
    );
    let (_, html) = get_text(app, &w.cy, &format!("/d/{}", w.doc)).await;
    assert_eq!(chips(&html), ["urgent"]);
    assert!(!html.contains("data-tag-edit"));
    // Nor does a writer of another space create one here: the space is not there for him.
    assert_eq!(new_tag(&w, &w.bob, w.hidden, "mine", "red").await.0, 404);

    // The tag of a space bob cannot read is not there for him: not on the object, not
    // among the options, not as a page, and not to be added by its id.
    assert_eq!(line(&w, &w.bob, w.doc).await, ["urgent"]);
    let (s, o) = api_get(app, &w.bob, &format!("/ui/tags/options?for={}", w.doc)).await;
    assert_eq!(s, 200);
    assert_eq!(
        o["current"],
        json!([{"id": urgent, "name": "urgent", "color": "blue"}])
    );
    assert_eq!(o["tags"].as_array().unwrap().len(), 1, "{o}");
    assert_eq!(o["can_create"], json!(true));
    assert_eq!(o["space"]["id"], json!(w.team));
    assert_eq!(get_text(app, &w.bob, &format!("/g/{secret}")).await.0, 404);
    let other = id_as(
        app,
        w.ada_id,
        "select document_create($1, 'Other', '')",
        &[w.team],
    )
    .await;
    assert_eq!(set(&w, &w.bob, other, &[secret]).await.0, 422);
    let (_, html) = get_text(app, &w.bob, "/ui/palette?q=%23sec").await;
    assert!(html.contains("No tag matches") && !html.contains(&secret.to_string()));
    // Ada has both among her options, her own space's first, the other with its space.
    let (_, o) = api_get(app, &w.ada, &format!("/ui/tags/options?for={}&q=", w.doc)).await;
    let names: Vec<&str> = o["tags"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["urgent", "secret"]);
    assert_eq!(o["tags"][1]["space_title"], json!("Hidden"));

    // Bob replaces the tags he sees. The one he does not see stays.
    let later = tag(&w, &w.bob, w.team, "later").await;
    let (s, html) = set(&w, &w.bob, w.doc, &[later]).await;
    assert_eq!(s, 200);
    assert_eq!(chips(&html), ["later"]);
    assert_eq!(line(&w, &w.ada, w.doc).await, ["later", "secret"]);
    // And when he removes everything he sees.
    assert_eq!(set(&w, &w.bob, w.doc, &[]).await.0, 200);
    assert_eq!(line(&w, &w.ada, w.doc).await, ["secret"]);
    assert!(line(&w, &w.bob, w.doc).await.is_empty());
    // The activity names to bob only what he can read.
    let (_, html) = get_text(app, &w.bob, &format!("/ui/activity/{}", w.doc)).await;
    assert!(!html.contains("secret"), "{html}");

    // An object bob cannot read is not found, whatever he asks about its tags.
    app.restrict(w.ada_id, other).await;
    assert_eq!(set(&w, &w.bob, other, &[later]).await.0, 404);
    assert_eq!(
        get_text(app, &w.bob, &format!("/ui/tags/line/{other}"))
            .await
            .0,
        404
    );
    assert_eq!(
        get_text(app, &w.bob, &format!("/ui/tags/options?for={other}"))
            .await
            .0,
        404
    );
}

#[tokio::test]
async fn a_name_is_unique_within_its_space_and_a_tag_is_renamed_and_recoloured() {
    let w = world().await;
    let app = &w.app;
    let urgent = tag(&w, &w.ada, w.team, "Urgent").await;
    // The same name in another case is the same tag; in another space it is another.
    assert_eq!(tag(&w, &w.bob, w.team, "URGENT").await, urgent);
    let elsewhere = tag(&w, &w.ada, w.hidden, "urgent").await;
    assert_ne!(elsewhere, urgent);
    let later = tag(&w, &w.ada, w.team, "later").await;
    assert_eq!(set(&w, &w.ada, w.doc, &[urgent]).await.0, 200);

    let edit = |c: &reqwest::Client, id: Uuid, name: &str, color: &str| {
        let req = c
            .post(app.url(&format!("/ui/tags/{id}")))
            .form(&[("name", name), ("color", color)]);
        async move {
            let r = req.send().await.unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    // A name that is taken in the space is refused, and says why.
    let (s, body) = edit(&w.ada, later, "urgent", "blue").await;
    assert_eq!(s, 409);
    assert!(
        body.contains("A tag with this name already exists in this space"),
        "{body}"
    );
    // A reader does not rename; the dialog is not for them either.
    assert_eq!(edit(&w.cy, urgent, "x", "blue").await.0, 404);
    assert_eq!(
        get_text(app, &w.cy, &format!("/ui/tags/{urgent}/edit"))
            .await
            .0,
        403
    );
    assert_eq!(edit(&w.ada, urgent, "", "blue").await.0, 422);
    assert_eq!(edit(&w.ada, urgent, "x", "magenta").await.0, 400);

    // Renamed and recoloured: everything that carries it shows the new name.
    let (s, html) = get_text(app, &w.bob, &format!("/ui/tags/{urgent}/edit")).await;
    assert_eq!(s, 200);
    assert!(html.contains("value=\"Urgent\""));
    let (s, _) = edit(&w.bob, urgent, "Important", "amber").await;
    assert_eq!(s, 200);
    assert_eq!(line(&w, &w.ada, w.doc).await, ["Important"]);
    let (_, html) = get_text(app, &w.ada, &format!("/g/{urgent}")).await;
    assert!(html.contains(">Important<") && html.contains("data-color=\"amber\""));
    // The old name is free again.
    assert_ne!(tag(&w, &w.ada, w.team, "urgent").await, urgent);

    // "#name" in the palette lists the tags the caller reads.
    let (_, html) = get_text(app, &w.ada, "/ui/palette?q=%23urg").await;
    assert!(html.contains("Tags") && html.contains(&elsewhere.to_string()));
    assert!(
        !html.contains(&urgent.to_string()),
        "renamed, no longer matches"
    );
    let (_, html) = get_text(app, &w.bob, "/ui/palette?q=%23").await;
    assert!(html.contains(&urgent.to_string()) && html.contains(&later.to_string()));
    assert!(!html.contains(&elsewhere.to_string()));
}

#[tokio::test]
async fn the_tag_page_shows_each_user_what_they_can_read() {
    let w = world().await;
    let app = &w.app;
    let urgent = tag(&w, &w.ada, w.team, "urgent").await;
    let private = id_as(
        app,
        w.ada_id,
        "select document_create($1, 'Salaries', '')",
        &[w.team],
    )
    .await;
    for obj in [w.doc, private] {
        assert_eq!(set(&w, &w.ada, obj, &[urgent]).await.0, 200);
    }

    // Everyone who reads the space sees both, and no hint.
    for c in [&w.ada, &w.bob, &w.cy] {
        let (s, html) = get_text(app, c, &format!("/g/{urgent}")).await;
        assert_eq!(s, 200);
        assert!(html.contains("Plan") && html.contains("Salaries") && html.contains("2 objects"));
        assert!(!html.contains("data-incomplete"));
    }
    // Only writers can change the tag.
    let (_, html) = get_text(app, &w.bob, &format!("/g/{urgent}")).await;
    assert!(html.contains("Delete tag"));
    let (_, html) = get_text(app, &w.cy, &format!("/g/{urgent}")).await;
    assert!(!html.contains("Delete tag") && !html.contains("Rename or recolour"));

    // One of the two becomes private to ada.
    app.restrict(w.ada_id, private).await;
    let (_, html) = get_text(app, &w.ada, &format!("/g/{urgent}")).await;
    assert!(html.contains("Salaries") && html.contains("2 objects"));
    let (_, html) = get_text(app, &w.bob, &format!("/g/{urgent}")).await;
    assert!(
        html.contains("Plan") && !html.contains("Salaries") && !html.contains(&private.to_string())
    );
    assert!(html.contains("1 object"));
    // The space now holds something bob cannot read: the list may be incomplete.
    assert!(html.contains("data-incomplete"), "{html}");
    // The count on the space's Tags tab is of what the reader can read.
    let (_, html) = get_text(app, &w.bob, &format!("/s/{}?tab=tags", w.team)).await;
    assert!(html.contains("1 object") && !html.contains("2 objects"));

    // Deleted objects are not listed.
    let r = w
        .ada
        .post(app.url(&format!("/ui/nodes/{}/delete", w.doc)))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let (_, html) = get_text(app, &w.bob, &format!("/g/{urgent}")).await;
    assert!(html.contains("Nothing carries this tag yet"), "{html}");

    // Someone who does not read the space does not find the tag.
    app.create_user("dee", "dee-password-1").await;
    let dee = app.login("dee", "dee-password-1").await;
    assert_eq!(get_text(app, &dee, &format!("/g/{urgent}")).await.0, 404);
    assert_eq!(get_text(app, &dee, &format!("/g/{}", UNKNOWN)).await.0, 404);
}

#[tokio::test]
async fn a_deleted_tag_is_gone_from_everything_and_comes_back_with_its_uses() {
    let w = world().await;
    let app = &w.app;
    let urgent = tag(&w, &w.ada, w.team, "urgent").await;
    let later = tag(&w, &w.ada, w.team, "later").await;
    assert_eq!(set(&w, &w.ada, w.doc, &[urgent, later]).await.0, 200);

    let post = |c: &reqwest::Client, path: String| {
        let req = c.post(app.url(&path));
        async move {
            let r = req.send().await.unwrap();
            (r.status().as_u16(), r.text().await.unwrap())
        }
    };
    // A reader does not delete it.
    assert_eq!(
        post(&w.cy, format!("/ui/nodes/{urgent}/delete")).await.0,
        403
    );
    let (s, body) = post(&w.bob, format!("/ui/nodes/{urgent}/delete")).await;
    assert_eq!(s, 200, "{body}");
    // The browser is sent to the tag's space.
    assert!(body.contains(&format!("/s/{}", w.team)), "{body}");

    assert_eq!(line(&w, &w.ada, w.doc).await, ["later"]);
    assert_eq!(get_text(app, &w.ada, &format!("/g/{urgent}")).await.0, 404);
    let (_, o) = api_get(app, &w.ada, &format!("/ui/tags/options?for={}", w.doc)).await;
    assert_eq!(o["tags"].as_array().unwrap().len(), 1);
    let fresh = id_as(
        app,
        w.ada_id,
        "select document_create($1, 'Fresh', '')",
        &[w.team],
    )
    .await;
    assert_eq!(
        set(&w, &w.ada, fresh, &[urgent]).await.0,
        422,
        "not to be added either"
    );
    let (_, html) = get_text(app, &w.ada, &format!("/s/{}?tab=tags", w.team)).await;
    assert!(!html.contains(&urgent.to_string()));
    // It lies in the trash.
    let (_, html) = get_text(app, &w.bob, "/trash").await;
    assert!(html.contains(&urgent.to_string()) && html.contains("Tag"));

    // Changing the tags meanwhile does not cut the deleted one off.
    assert_eq!(set(&w, &w.ada, w.doc, &[]).await.0, 200);
    // While another tag has taken the name, the old one does not come back.
    let second = tag(&w, &w.ada, w.team, "Urgent").await;
    assert_ne!(second, urgent);
    let (s, body) = post(&w.bob, format!("/ui/nodes/{urgent}/restore")).await;
    assert_eq!(s, 422);
    assert!(body.contains("A tag with this name exists"), "{body}");
    assert_eq!(
        post(&w.ada, format!("/ui/nodes/{second}/delete")).await.0,
        200
    );
    assert_eq!(
        post(&w.bob, format!("/ui/nodes/{urgent}/restore")).await.0,
        200
    );
    assert_eq!(line(&w, &w.ada, w.doc).await, ["urgent"]);
    assert_eq!(get_text(app, &w.ada, &format!("/g/{urgent}")).await.0, 200);

    // A tag does not move to another space.
    let (s, _) = api_send(
        app,
        &w.ada,
        Method::POST,
        &format!("/ui/nodes/{urgent}/move"),
        json!({}),
    )
    .await;
    assert!(s.as_u16() >= 400);
    let moved = sqlx::query("select object_move($1, $2)")
        .bind(urgent)
        .bind(w.hidden)
        .execute(&mut *facets::db::begin_as(&app.pool, w.ada_id).await.unwrap())
        .await;
    assert!(
        moved
            .unwrap_err()
            .to_string()
            .contains("a tag stays in its space")
    );
}

#[tokio::test]
async fn rows_and_search_results_are_narrowed_by_tags() {
    let w = world().await;
    let app = &w.app;
    let a = tag(&w, &w.ada, w.team, "alpha").await;
    let b = tag(&w, &w.ada, w.team, "beta").await;
    let table = id_as(
        app,
        w.ada_id,
        "select datatable_create($1, 'Orders')",
        &[w.team],
    )
    .await;
    app.exec_as(
        w.ada_id,
        &[("select datatable_add_column($1, 'Name', 'text')", &[table])],
    )
    .await;
    let mut rows = Vec::new();
    for (name, tags) in [
        ("both", vec![a, b]),
        ("alpha only", vec![a]),
        ("beta only", vec![b]),
        ("none", vec![]),
    ] {
        let row = id_as(
            app,
            w.ada_id,
            &format!("select row_create($1, '{{\"Name\": \"{name}\"}}')"),
            &[table],
        )
        .await;
        assert_eq!(set(&w, &w.ada, row, &tags).await.0, 200);
        rows.push(row);
    }
    let names = |p: &Value| -> Vec<String> {
        let mut v: Vec<String> = p["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| {
                r["cells"]
                    .as_object()
                    .unwrap()
                    .values()
                    .next()
                    .unwrap()
                    .as_str()
                    .unwrap()
                    .to_string()
            })
            .collect();
        v.sort();
        v
    };
    let filtered = |op: &str, tags: Value| {
        let f = json!([{"col": "tags", "op": op, "value": tags}]).to_string();
        format!("/api/tables/{table}/rows?filters={}", urlencode(&f))
    };
    let (s, p) = api_get(app, &w.ada, &filtered("has_any", json!([a, b]))).await;
    assert_eq!(s, 200, "{p}");
    assert_eq!(names(&p), ["alpha only", "beta only", "both"]);
    let (_, p) = api_get(app, &w.ada, &filtered("has_all", json!([a, b]))).await;
    assert_eq!(names(&p), ["both"]);
    let (_, p) = api_get(app, &w.ada, &filtered("has_none", json!([a]))).await;
    assert_eq!(names(&p), ["beta only", "none"]);
    let (_, p) = api_get(app, &w.ada, &filtered("has_any", json!([a]))).await;
    assert_eq!(names(&p), ["alpha only", "both"]);
    // Not a list of ids, and not an operator of tags.
    assert_eq!(
        api_get(app, &w.ada, &filtered("has_any", json!(["alpha"])))
            .await
            .0,
        400
    );
    assert_eq!(
        api_get(app, &w.ada, &filtered("contains", json!([a])))
            .await
            .0,
        400
    );

    // A saved view keeps the filter, and a deleted tag matches nothing.
    let (s, v) = api_send(
        app,
        &w.ada,
        Method::POST,
        "/api/views/query",
        json!({"source": table, "renderer": "grid",
               "config": {"filters": [{"column": "tags", "op": "has_all", "value": [a, b], "label": "alpha, beta"}]}}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["rows"].as_array().map(Vec::len), Some(1), "{v}");
    let r = w
        .ada
        .post(app.url(&format!("/ui/nodes/{b}/delete")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let (_, p) = api_get(app, &w.ada, &filtered("has_any", json!([b]))).await;
    assert!(names(&p).is_empty());
    let (_, p) = api_get(app, &w.ada, &filtered("has_none", json!([b]))).await;
    assert_eq!(names(&p).len(), 4);

    // Search within a tag.
    let plan = id_as(
        app,
        w.ada_id,
        "select document_create($1, 'Budget plan', 'Numbers for the budget.')",
        &[w.team],
    )
    .await;
    let other = id_as(
        app,
        w.ada_id,
        "select document_create($1, 'Budget notes', 'More about the budget.')",
        &[w.team],
    )
    .await;
    assert_eq!(set(&w, &w.ada, plan, &[a]).await.0, 200);
    let (_, html) = get_text(app, &w.ada, "/search?q=budget").await;
    assert!(html.contains(&plan.to_string()) && html.contains(&other.to_string()));
    assert!(html.contains("data-tag-filter"), "the filter is offered");
    let (_, html) = get_text(app, &w.ada, &format!("/search?q=budget&tag={a}")).await;
    assert!(
        html.contains(&plan.to_string()) && !html.contains(&other.to_string()),
        "{html}"
    );
    assert!(html.contains("Remove the tag filter") && html.contains("1 result"));
    // The type filter keeps the tag.
    assert!(
        html.contains(&format!("type=document&amp;tag={a}"))
            || html.contains(&format!("type=document&tag={a}"))
    );
    // A tag the reader cannot see, or that is gone, is no filter.
    let secret = tag(&w, &w.ada, w.hidden, "secret").await;
    let (_, html) = get_text(app, &w.bob, &format!("/search?q=budget&tag={secret}")).await;
    assert!(html.contains("2 results") && html.contains("data-tag-filter"));
    let (_, html) = get_text(app, &w.ada, &format!("/search?q=budget&tag={b}")).await;
    assert!(html.contains("2 results"));
    let (_, html) = get_text(app, &w.ada, "/search?q=budget&tag=nonsense").await;
    assert!(html.contains("2 results"));
}

fn urlencode(s: &str) -> String {
    s.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}
