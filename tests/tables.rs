mod common;

use common::*;
use reqwest::Method;
use serde_json::{Value, json};
use uuid::Uuid;

async fn seed_table(app: &TestApp, name: &str) -> Uuid {
    app.as_master::<Uuid>("select object_id from datatable where name = $1", &[name])
        .await
}

fn col(schema: &Value, name: &str) -> i64 {
    schema["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("no column {name}"))["id"]
        .as_i64()
        .unwrap()
}

#[tokio::test]
async fn columns_rows_and_cells_of_every_kind() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let home = home(&app).await;
    let companies = seed_table(&app, "Companies").await;
    let t = create_node(&app, &ada, home, "datatable").await;
    assert_eq!(rename(&app, &ada, t, "Projects").await, 200);

    // A new table has a primary "Name" column.
    let (s, schema) = api_get(&app, &ada, &format!("/api/tables/{t}/schema")).await;
    assert_eq!(s, 200);
    assert_eq!(schema["name"], "Projects");
    assert_eq!(schema["columns"].as_array().unwrap().len(), 1);
    assert_eq!(schema["columns"][0]["primary"], true);
    // One column is "1 column".
    let (_, html) = get_text(&app, &ada, &format!("/t/{t}")).await;
    assert!(html.contains(">1 column<"), "{html}");
    assert_eq!(schema["rights"].as_i64().unwrap() & 8, 8);
    assert_eq!(schema["incomplete"], false);

    let kinds = [
        ("Budget", "integer"),
        ("Score", "numeric"),
        ("Done", "boolean"),
        ("Due", "date"),
        ("Started", "timestamp"),
        ("Brief", "richtext"),
    ];
    for (name, kind) in kinds {
        let (s, _) = api_send(
            &app,
            &ada,
            Method::POST,
            &format!("/api/tables/{t}/columns"),
            json!({"name": name, "kind": kind}),
        )
        .await;
        assert_eq!(s, 201, "{kind}");
    }
    let (s, _) = api_send(
        &app,
        &ada,
        Method::POST,
        &format!("/api/tables/{t}/columns"),
        json!({"name": "Client", "kind": "relation", "target": companies}),
    )
    .await;
    assert_eq!(s, 201);
    let (s, _) = api_send(
        &app,
        &ada,
        Method::POST,
        &format!("/api/tables/{t}/columns"),
        json!({"name": "Bad", "kind": "relation"}),
    )
    .await;
    assert_eq!(s, 422);
    let (s, _) = api_send(
        &app,
        &ada,
        Method::POST,
        &format!("/api/tables/{t}/columns"),
        json!({"name": "Bad", "kind": "money"}),
    )
    .await;
    assert_eq!(s, 400);

    let (_, schema) = api_get(&app, &ada, &format!("/api/tables/{t}/schema")).await;
    let name = col(&schema, "Name");
    let budget = col(&schema, "Budget");
    let score = col(&schema, "Score");
    let done = col(&schema, "Done");
    let due = col(&schema, "Due");
    let started = col(&schema, "Started");
    let brief = col(&schema, "Brief");
    let client = col(&schema, "Client");
    assert_eq!(
        schema["columns"]
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["id"] == client)
            .unwrap()["target"],
        json!(companies)
    );

    // Relation lookup: candidate rows of the target table.
    let (s, cands) = api_get(
        &app,
        &ada,
        &format!("/api/tables/{t}/lookup?column={client}&q=acme"),
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(cands.as_array().unwrap().len(), 1);
    let acme = cands[0]["id"].as_str().unwrap().to_string();
    assert_eq!(cands[0]["title"], "Acme GmbH");

    // Create rows with values of every kind.
    let (s, row) = api_send(
        &app,
        &ada,
        Method::POST,
        &format!("/api/tables/{t}/rows"),
        json!({
            name.to_string(): "Apollo",
            budget.to_string(): 1200,
            score.to_string(): "4.5",
            done.to_string(): true,
            due.to_string(): "2026-03-01",
            started.to_string(): "2026-02-01T09:30:00Z",
            client.to_string(): acme,
        }),
    )
    .await;
    assert_eq!(s, 201, "{row}");
    let r1 = row["id"].as_str().unwrap().to_string();
    assert_eq!(row["cells"][name.to_string()], "Apollo");
    assert_eq!(row["cells"][budget.to_string()], 1200);
    assert_eq!(row["cells"][done.to_string()], true);
    assert_eq!(row["cells"][due.to_string()], "2026-03-01");
    assert_eq!(row["relations"][client.to_string()]["title"], "Acme GmbH");
    assert_eq!(row["relations"][client.to_string()]["access"], true);
    for n in ["Gemini", "Mercury", "artemis"] {
        let (s, _) = api_send(
            &app,
            &ada,
            Method::POST,
            &format!("/api/tables/{t}/rows"),
            json!({name.to_string(): n, budget.to_string(): n.len()}),
        )
        .await;
        assert_eq!(s, 201);
    }
    let (s, _) = api_send(
        &app,
        &ada,
        Method::POST,
        &format!("/api/tables/{t}/rows"),
        json!({}),
    )
    .await;
    assert_eq!(s, 201);

    // Cell updates, typed and validated.
    let path = format!("/api/tables/{t}/rows/{r1}");
    let (s, row) = api_send(
        &app,
        &ada,
        Method::PATCH,
        &path,
        json!({budget.to_string(): "1500", done.to_string(): false}),
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(row["cells"][budget.to_string()], 1500);
    assert_eq!(row["cells"][done.to_string()], false);
    for bad in [
        json!({budget.to_string(): 1.5}),
        json!({budget.to_string(): "many"}),
        json!({done.to_string(): "yes"}),
        json!({due.to_string(): "not a date"}),
        json!({"9999": 1}),
        json!({client.to_string(): "nope"}),
    ] {
        let (s, _) = api_send(&app, &ada, Method::PATCH, &path, bad.clone()).await;
        assert_eq!(s, 400, "{bad}");
    }
    let (s, _) = api_send(
        &app,
        &ada,
        Method::PATCH,
        &path,
        json!({client.to_string(): Uuid::new_v4()}),
    )
    .await;
    assert_eq!(s, 422);
    let (s, _) = api_send(
        &app,
        &ada,
        Method::PATCH,
        &path,
        json!({brief.to_string(): "x"}),
    )
    .await;
    assert_eq!(s, 400, "rich text only through its editor");
    let (s, row) = api_send(
        &app,
        &ada,
        Method::PATCH,
        &path,
        json!({client.to_string(): null}),
    )
    .await;
    assert_eq!(s, 200);
    assert!(row["relations"][client.to_string()].is_null());

    // Paging, sorting, filtering and search.
    let (s, page) = api_get(
        &app,
        &ada,
        &format!("/api/tables/{t}/rows?page=1&size=2&sort={name}&dir=asc"),
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(page["last_row"], 5);
    assert_eq!(page["last_page"], 3);
    assert_eq!(page["data"].as_array().unwrap().len(), 2);
    assert_eq!(page["data"][0]["cells"][name.to_string()], "Apollo");
    assert_eq!(
        page["data"][1]["cells"][name.to_string()],
        "artemis",
        "case-insensitive sort"
    );
    let (_, page) = api_get(
        &app,
        &ada,
        &format!("/api/tables/{t}/rows?sort={budget}&dir=desc"),
    )
    .await;
    assert_eq!(page["data"][0]["cells"][name.to_string()], "Apollo");
    let filters = |f: Value| format!("/api/tables/{t}/rows?filters={}", urlencode(&f.to_string()));
    let count = |v: &Value| v["last_row"].as_i64().unwrap();
    let (_, p) = api_get(
        &app,
        &ada,
        &filters(json!([{"col": name, "op": "contains", "value": "MER"}])),
    )
    .await;
    assert_eq!(count(&p), 1);
    let (_, p) = api_get(
        &app,
        &ada,
        &filters(json!([{"col": name, "op": "equals", "value": "Gemini"}])),
    )
    .await;
    assert_eq!(count(&p), 1);
    let (_, p) = api_get(&app, &ada, &filters(json!([{"col": name, "op": "empty"}]))).await;
    assert_eq!(count(&p), 1);
    let (_, p) = api_get(
        &app,
        &ada,
        &filters(json!([{"col": budget, "op": ">", "value": 6}])),
    )
    .await;
    assert_eq!(count(&p), 3);
    let (_, p) = api_get(
        &app,
        &ada,
        &filters(json!([{"col": budget, "op": "between", "value": 6, "value2": 7}])),
    )
    .await;
    assert_eq!(count(&p), 3);
    let (_, p) = api_get(
        &app,
        &ada,
        &filters(json!([{"col": done, "op": "is", "value": false}])),
    )
    .await;
    assert_eq!(count(&p), 5);
    let (_, p) = api_get(
        &app,
        &ada,
        &filters(json!([{"col": due, "op": "<", "value": "2027-01-01"}])),
    )
    .await;
    assert_eq!(count(&p), 1);
    let (_, p) = api_get(
        &app,
        &ada,
        &filters(json!([{"col": client, "op": "is", "value": null}])),
    )
    .await;
    assert_eq!(count(&p), 5);
    let (s, _) = api_get(
        &app,
        &ada,
        &filters(json!([{"col": done, "op": "contains", "value": "x"}])),
    )
    .await;
    assert_eq!(s, 400);
    let (_, p) = api_get(&app, &ada, &format!("/api/tables/{t}/rows?q=%25")).await;
    assert_eq!(count(&p), 0, "wildcards are literal");
    let (_, p) = api_get(&app, &ada, &format!("/api/tables/{t}/rows?q=emi")).await;
    assert_eq!(count(&p), 2);

    // Columns: rename, drop, but never the primary.
    let (s, _) = api_send(
        &app,
        &ada,
        Method::PATCH,
        &format!("/api/columns/{score}"),
        json!({"name": "Rating"}),
    )
    .await;
    assert_eq!(s, 204);
    let (s, _) = api_send(
        &app,
        &ada,
        Method::DELETE,
        &format!("/api/columns/{started}"),
        json!(null),
    )
    .await;
    assert_eq!(s, 204);
    let (s, _) = api_send(
        &app,
        &ada,
        Method::DELETE,
        &format!("/api/columns/{name}"),
        json!(null),
    )
    .await;
    assert_eq!(s, 422);
    let (_, schema) = api_get(&app, &ada, &format!("/api/tables/{t}/schema")).await;
    assert_eq!(col(&schema, "Rating"), score);
    assert!(
        !schema["columns"]
            .as_array()
            .unwrap()
            .iter()
            .any(|c| c["name"] == "Started")
    );
    let (_, row) = api_get(&app, &ada, &path).await;
    assert!(row["cells"].get(started.to_string()).is_none());

    // The row page and the side panel render the properties.
    let (s, html) = get_text(&app, &ada, &format!("/t/{t}/r/{r1}")).await;
    assert_eq!(s, 200);
    assert!(html.contains("Apollo") && html.contains("Rating") && html.contains("data-editor"));
    let (s, html) = get_text(&app, &ada, &format!("/t/{t}/r/{r1}?panel=1")).await;
    assert_eq!(s, 200);
    assert!(html.contains("Open as page") && !html.contains("<html"));
    let (s, html) = get_text(&app, &ada, &format!("/t/{t}")).await;
    assert_eq!(s, 200);
    assert!(html.contains("data-grid"));
    // A row id under the wrong table is not found.
    assert_eq!(
        get_text(&app, &ada, &format!("/t/{companies}/r/{r1}"))
            .await
            .0,
        404
    );

    // Deleting a row moves it to the trash, where it shows its title; restoring brings it back.
    let (s, _) = api_send(&app, &ada, Method::DELETE, &path, json!(null)).await;
    assert_eq!(s, 204);
    assert_eq!(api_get(&app, &ada, &path).await.0, 404);
    assert_eq!(get_text(&app, &ada, &format!("/t/{t}/r/{r1}")).await.0, 404);
    let (_, p) = api_get(&app, &ada, &format!("/api/tables/{t}/rows")).await;
    assert_eq!(count(&p), 4);
    let (_, trash) = get_text(&app, &ada, "/trash").await;
    assert!(trash.contains("Apollo"), "row title in trash");
    let r = ada
        .post(app.url(&format!("/ui/nodes/{r1}/restore")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(api_get(&app, &ada, &path).await.0, 200);

    // Requests without a session answer 401.
    let anon = app.client();
    assert_eq!(
        anon.get(app.url(&format!("/api/tables/{t}/rows")))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    app.stop().await;
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[tokio::test]
async fn restricted_rows_are_hidden_and_read_only_tables_refuse_edits() {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let home = home(&app).await;
    let companies = seed_table(&app, "Companies").await;
    let contacts = seed_table(&app, "Contacts").await;

    let t = create_node(&app, &ada, home, "datatable").await;
    let (_, schema) = api_get(&app, &ada, &format!("/api/tables/{t}/schema")).await;
    let name = col(&schema, "Name");
    let mut ids = Vec::new();
    for n in ["Open", "Secret"] {
        let (_, r) = api_send(
            &app,
            &ada,
            Method::POST,
            &format!("/api/tables/{t}/rows"),
            json!({name.to_string(): n}),
        )
        .await;
        ids.push(r["id"].as_str().unwrap().parse::<Uuid>().unwrap());
    }
    app.restrict(ada_id, ids[1]).await;

    // Bob sees one row and the incomplete flag; Ada sees both and no flag.
    let (_, p) = api_get(&app, &bob, &format!("/api/tables/{t}/rows")).await;
    assert_eq!(p["last_row"], 1);
    assert_eq!(p["incomplete"], true);
    let (_, s) = api_get(&app, &bob, &format!("/api/tables/{t}/schema")).await;
    assert_eq!(s["incomplete"], true);
    let (_, html) = get_text(&app, &bob, &format!("/t/{t}")).await;
    assert!(html.contains("May be incomplete: parts of this table are not visible to you"));
    let (_, p) = api_get(&app, &ada, &format!("/api/tables/{t}/rows")).await;
    assert_eq!(p["last_row"], 2);
    assert_eq!(p["incomplete"], false);
    // The hidden row is not found, for reading and for writing.
    let secret = format!("/api/tables/{t}/rows/{}", ids[1]);
    assert_eq!(api_get(&app, &bob, &secret).await.0, 404);
    assert_eq!(
        api_send(
            &app,
            &bob,
            Method::PATCH,
            &secret,
            json!({name.to_string(): "x"})
        )
        .await
        .0,
        404
    );
    assert_eq!(
        api_send(&app, &bob, Method::DELETE, &secret, json!(null))
            .await
            .0,
        404
    );
    assert_eq!(
        get_text(&app, &bob, &format!("/t/{t}/r/{}", ids[1]))
            .await
            .0,
        404
    );

    // A relation to an unreadable row shows "No access", without its title.
    let acme = app
        .as_master::<Uuid>(
            "select r.object_id from datatable d join facet_def f on f.id = d.row_facet, lateral (select id as object_id from object where facet_id = f.id) r where d.name = 'Companies' order by r.object_id limit 1",
            &[],
        )
        .await;
    let system = facets::auth::SYSTEM;
    app.restrict(system, acme).await;
    let (_, p) = api_get(&app, &bob, &format!("/api/tables/{contacts}/rows")).await;
    let (_, cs) = api_get(&app, &bob, &format!("/api/tables/{contacts}/schema")).await;
    let company = col(&cs, "Company").to_string();
    let rels: Vec<&Value> = p["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| &r["relations"][&company])
        .collect();
    assert!(
        rels.iter()
            .any(|r| r["access"] == false && r["title"].is_null()),
        "{rels:?}"
    );
    let r = bob
        .get(app.url(&format!("/api/tables/{companies}/rows")))
        .send()
        .await
        .unwrap();
    let st = r.status();
    let p: Value =
        serde_json::from_str(&r.text().await.unwrap()).unwrap_or_else(|e| panic!("{st} {e}"));
    assert_eq!(p["last_row"], 1, "{p}");

    // Read-only access: Ada restricts the table and grants Bob read.
    app.exec_as(
        ada_id,
        &[
            ("select acl_override($1)", &[t]),
            ("select acl_set_inherits($1, false)", &[t]),
            ("select acl_grant($1, $2, 1)", &[t, bob_id]),
        ],
    )
    .await;
    let (_, s) = api_get(&app, &bob, &format!("/api/tables/{t}/schema")).await;
    assert_eq!(s["rights"], 1);
    let open = format!("/api/tables/{t}/rows/{}", ids[0]);
    assert_eq!(api_get(&app, &bob, &open).await.0, 200);
    assert_eq!(
        api_send(
            &app,
            &bob,
            Method::PATCH,
            &open,
            json!({name.to_string(): "x"})
        )
        .await
        .0,
        403
    );
    assert_eq!(
        api_send(
            &app,
            &bob,
            Method::POST,
            &format!("/api/tables/{t}/rows"),
            json!({})
        )
        .await
        .0,
        403
    );
    assert_eq!(
        api_send(
            &app,
            &bob,
            Method::POST,
            &format!("/api/tables/{t}/columns"),
            json!({"name": "X", "kind": "text"})
        )
        .await
        .0,
        403
    );
    assert_eq!(
        api_send(
            &app,
            &bob,
            Method::PATCH,
            &format!("/api/columns/{name}"),
            json!({"name": "X"})
        )
        .await
        .0,
        403
    );
    let (_, html) = get_text(&app, &bob, &format!("/t/{t}/r/{}", ids[0])).await;
    assert!(html.contains("readonly"));
    // A stranger table is not found at all.
    app.exec_as(ada_id, &[("select acl_grant($1, $2, 0)", &[t, bob_id])])
        .await;
    assert_eq!(
        api_get(&app, &bob, &format!("/api/tables/{t}/schema"))
            .await
            .0,
        404
    );
    assert_eq!(
        api_get(&app, &bob, &format!("/api/tables/{t}/rows"))
            .await
            .0,
        404
    );
    app.stop().await;
}

#[tokio::test]
async fn live_events_reach_readable_scopes_only() {
    use futures::StreamExt;
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let home = home(&app).await;
    let t = create_node(&app, &ada, home, "datatable").await;
    let hidden = create_node(&app, &ada, home, "document").await;
    app.restrict(ada_id, hidden).await;
    let (_, schema) = api_get(&app, &ada, &format!("/api/tables/{t}/schema")).await;
    let name = col(&schema, "Name");

    let res = bob
        .get(app.url(&format!("/events?scope={t}&scope={hidden}")))
        .send()
        .await
        .unwrap();
    assert_eq!(res.status(), 200);
    assert!(
        res.headers()["content-type"]
            .to_str()
            .unwrap()
            .starts_with("text/event-stream")
    );
    let mut stream = res.bytes_stream();
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;

    // A change to the hidden document must not arrive; a new row in the table must.
    let r = ada
        .post(app.url(&format!("/ui/nodes/{hidden}/rename")))
        .form(&[("title", "Private")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    let (_, row) = api_send(
        &app,
        &ada,
        Method::POST,
        &format!("/api/tables/{t}/rows"),
        json!({name.to_string(): "Live"}),
    )
    .await;
    let row_id = row["id"].as_str().unwrap().to_string();

    let mut got = String::new();
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    while !got.contains(&row_id) && tokio::time::Instant::now() < deadline {
        if let Ok(Some(Ok(chunk))) =
            tokio::time::timeout(std::time::Duration::from_millis(500), stream.next()).await
        {
            got.push_str(&String::from_utf8_lossy(&chunk));
        }
    }
    assert!(got.contains(&format!("\"object\":\"{row_id}\"")), "{got}");
    assert!(got.contains(&format!("\"container\":\"{t}\"")));
    assert!(
        !got.contains(&hidden.to_string()),
        "hidden scope leaked: {got}"
    );

    // A schema change arrives with the table as the object.
    let (s, _) = api_send(
        &app,
        &ada,
        Method::POST,
        &format!("/api/tables/{t}/columns"),
        json!({"name": "Note", "kind": "text"}),
    )
    .await;
    assert_eq!(s, 201);
    let deadline = tokio::time::Instant::now() + std::time::Duration::from_secs(5);
    let marker = format!("\"object\":\"{t}\"");
    while !got.contains(&marker) && tokio::time::Instant::now() < deadline {
        if let Ok(Some(Ok(chunk))) =
            tokio::time::timeout(std::time::Duration::from_millis(500), stream.next()).await
        {
            got.push_str(&String::from_utf8_lossy(&chunk));
        }
    }
    assert!(got.contains(&marker), "{got}");

    // Without a session: 401.
    assert_eq!(
        app.client()
            .get(app.url(&format!("/events?scope={t}")))
            .send()
            .await
            .unwrap()
            .status(),
        401
    );
    drop(stream);
    app.stop().await;
}
