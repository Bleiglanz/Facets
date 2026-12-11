//! Tickets: numbering, the workflow, catalog-driven fields, the assignee, and the pages.

mod common;

use common::*;
use reqwest::Method;
use serde_json::{Value, json};
use uuid::Uuid;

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

async fn new_ticket(app: &TestApp, c: &reqwest::Client, space: Uuid, title: &str) -> (u16, Value) {
    let r = c
        .post(app.url("/ui/tickets"))
        .form(&[
            ("container", space.to_string()),
            ("title", title.to_string()),
        ])
        .send()
        .await
        .unwrap();
    let s = r.status().as_u16();
    (s, r.json().await.unwrap_or(Value::Null))
}

async fn set_state(app: &TestApp, c: &reqwest::Client, id: &str, state: &str) -> u16 {
    c.post(app.url(&format!("/ui/nodes/{id}/state")))
        .form(&[("state", state)])
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

struct World {
    app: TestApp,
    ada: reqwest::Client,
    bob: reqwest::Client,
    cy: reqwest::Client,
    ada_id: Uuid,
    bob_id: Uuid,
    space: Uuid,
}

/// Ada owns a restricted space; Bob may read it; Cy has no access.
async fn world() -> World {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    app.create_user("cy", "cy-password-12").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let cy = app.login("cy", "cy-password-12").await;
    let space = create_node(&app, &ada, home(&app).await, "space").await;
    app.restrict(ada_id, space).await;
    let r = ada
        .post(app.url(&format!("/ui/share/{space}/grant")))
        .form(&[("principal", bob_id.to_string()), ("rights", "1".into())])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    World {
        app,
        ada,
        bob,
        cy,
        ada_id,
        bob_id,
        space,
    }
}

#[tokio::test]
async fn numbers_are_unique_under_concurrent_creation_and_never_change() {
    let w = world().await;
    let app = &w.app;
    let mut tasks = Vec::new();
    for i in 0..24 {
        let (c, url, space) = (w.ada.clone(), app.url("/ui/tickets"), w.space);
        tasks.push(tokio::spawn(async move {
            let r = c
                .post(url)
                .form(&[
                    ("container", space.to_string()),
                    ("title", format!("Ticket {i}")),
                ])
                .send()
                .await
                .unwrap();
            assert_eq!(r.status().as_u16(), 201);
            r.json::<Value>().await.unwrap()["number"].as_i64().unwrap()
        }));
    }
    let mut numbers = Vec::new();
    for t in tasks {
        numbers.push(t.await.unwrap());
    }
    numbers.sort();
    let before = numbers.len();
    numbers.dedup();
    assert_eq!(numbers.len(), before, "every ticket has its own number");
    assert_eq!(numbers.len(), 24);

    // The number is fixed: not through the row API (it is no column), not in SQL.
    let id: Uuid = app
        .as_master(
            "select object_id from ticket where number = $1::bigint",
            &[&numbers[0].to_string()],
        )
        .await;
    let mut owner = app.owner().await;
    let err = sqlx::query("update ticket set number = number + 1000 where object_id = $1")
        .bind(id)
        .execute(&mut owner)
        .await
        .unwrap_err();
    assert!(
        err.to_string().contains("a ticket keeps its number"),
        "{err}"
    );
    let (_, schema) = api_get(app, &w.ada, &format!("/api/tables/{}/schema", w.space)).await;
    assert!(
        schema["columns"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["name"] != "Number")
    );

    // Creating needs write on the space; without access the space does not exist.
    assert_eq!(new_ticket(app, &w.bob, w.space, "No").await.0, 403);
    assert_eq!(new_ticket(app, &w.cy, w.space, "No").await.0, 404);
    // Tickets live in spaces only.
    let doc = create_node(app, &w.ada, w.space, "document").await;
    assert_eq!(new_ticket(app, &w.ada, doc, "No").await.0, 404);
    w.app.stop().await;
}

#[tokio::test]
async fn transitions_follow_the_workflow() {
    let w = world().await;
    let app = &w.app;
    let (s, t) = new_ticket(app, &w.ada, w.space, "Printer on fire").await;
    assert_eq!(s, 201);
    let id = t["id"].as_str().unwrap().to_string();
    let state = |c: &reqwest::Client| {
        let (c, path) = (c.clone(), format!("/api/tables/{}/rows/{id}", w.space));
        async move { api_get(app, &c, &path).await.1["meta"]["state"].clone() }
    };
    assert_eq!(
        state(&w.ada).await,
        "open",
        "a ticket starts in the initial state"
    );

    // open -> on hold is no transition of the workflow; open -> in progress is.
    assert_eq!(set_state(app, &w.ada, &id, "on hold").await, 422);
    assert_eq!(state(&w.ada).await, "open");
    assert_eq!(set_state(app, &w.ada, &id, "in progress").await, 200);
    assert_eq!(set_state(app, &w.ada, &id, "on hold").await, 200);
    assert_eq!(
        set_state(app, &w.ada, &id, "closed").await,
        422,
        "on hold goes back to in progress only"
    );
    assert_eq!(set_state(app, &w.ada, &id, "no such state").await, 422);
    assert_eq!(set_state(app, &w.ada, &id, "in progress").await, 200);
    assert_eq!(set_state(app, &w.ada, &id, "closed").await, 200);
    assert_eq!(state(&w.bob).await, "closed");

    // A reader cannot move it; a stranger cannot see it.
    assert_eq!(set_state(app, &w.bob, &id, "open").await, 403);
    assert_eq!(set_state(app, &w.cy, &id, "open").await, 404);

    // The board has the workflow's states in order, the card in its column, and offers
    // the reader no moves.
    let board = |c: &reqwest::Client| {
        let c = c.clone();
        let body = json!({"source": w.space, "renderer": "board", "config": {"group_by": "state"}});
        async move { api_send(app, &c, Method::POST, "/api/views/query", body).await }
    };
    let (s, b) = board(&w.ada).await;
    assert_eq!(s, 200);
    let states: Vec<_> = b["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["key"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(states, ["open", "in progress", "on hold", "closed"]);
    assert_eq!(b["rows"][0]["id"], id.as_str());
    assert_eq!(b["rows"][0]["meta"]["state"], "closed");
    assert_eq!(b["rows"][0]["meta"]["to"], json!(["open"]));
    let (_, b) = board(&w.bob).await;
    assert_eq!(b["rows"][0]["meta"]["to"], json!([]), "{b}");
    assert_eq!(board(&w.cy).await.0, 404);

    // The state badge of the page offers exactly the allowed transitions.
    let (_, widget) = get_text(app, &w.ada, &format!("/ui/nodes/{id}/state")).await;
    assert!(
        widget.contains("closed") && widget.contains("open") && !widget.contains("on hold"),
        "{widget}"
    );
    w.app.stop().await;
}

#[tokio::test]
async fn fields_come_from_the_catalog_and_the_assignee_is_an_edge() {
    let w = world().await;
    let app = &w.app;
    let (_, t) = new_ticket(app, &w.ada, w.space, "Order new chairs").await;
    let id: Uuid = t["id"].as_str().unwrap().parse().unwrap();
    let rows = format!("/api/tables/{}/rows", w.space);
    let one = format!("{rows}/{id}");

    let (s, schema) = api_get(app, &w.ada, &format!("/api/tables/{}/schema", w.space)).await;
    assert_eq!(s, 200);
    assert_eq!(schema["tickets"], true);
    let (title, assignee, priority, due) = (
        col(&schema, "Title"),
        col(&schema, "Assignee"),
        col(&schema, "Priority"),
        col(&schema, "Due"),
    );
    assert_eq!(schema["primary"], title);

    // The master adds a column to the ticket facet: it is in the schema, on the page, and
    // can be edited, without a line of code knowing it.
    let master = app.master().await;
    let master_id: Uuid = app.as_master("select system_principal()", &[]).await;
    app.exec_as(
        master_id,
        &[(
            "select facet_add_column(facet('ticket'), 'Cost centre', 'integer')",
            &[],
        )],
    )
    .await;
    let (_, schema) = api_get(app, &w.ada, &format!("/api/tables/{}/schema", w.space)).await;
    let cost = col(&schema, "Cost centre");
    let (s, row) = api_send(
        app,
        &w.ada,
        Method::PATCH,
        &one,
        json!({cost.to_string(): 4711}),
    )
    .await;
    assert_eq!(s, 200, "{row}");
    assert_eq!(row["cells"][cost.to_string()], 4711);
    let (_, page) = get_text(app, &w.ada, &format!("/k/{id}")).await;
    assert!(
        page.contains("Cost centre") && page.contains("4711"),
        "the property list is built from the catalog"
    );
    assert!(page.contains(&format!("T-{}", t["number"])));
    drop(master);

    // Ordinary people cannot change the fields of tickets from a space.
    let (s, _) = api_send(
        app,
        &w.ada,
        Method::POST,
        &format!("/api/tables/{}/columns", w.space),
        json!({"name": "X", "kind": "text"}),
    )
    .await;
    assert_eq!(s, 422);

    // The priority is a select column with four options, each with its colour; a new
    // ticket has "normal".
    let options = schema["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["id"] == priority)
        .unwrap()["choices"]
        .clone();
    assert_eq!(
        options
            .as_array()
            .unwrap()
            .iter()
            .map(|o| (o["label"].as_str().unwrap(), o["color"].as_str().unwrap()))
            .collect::<Vec<_>>(),
        vec![
            ("low", "gray"),
            ("normal", "blue"),
            ("high", "amber"),
            ("urgent", "red")
        ]
    );
    let option = |label: &str| {
        options
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["label"] == label)
            .unwrap()["id"]
            .as_i64()
            .unwrap()
    };
    let (_, fresh) = api_get(app, &w.ada, &one).await;
    assert_eq!(fresh["cells"][priority.to_string()], option("normal"));

    // Title, priority and due date are cells like any other.
    let (s, row) = api_send(app, &w.ada, Method::PATCH, &one, json!({
        title.to_string(): "Order twelve chairs", priority.to_string(): option("urgent"), due.to_string(): "2027-01-15",
    })).await;
    assert_eq!(s, 200, "{row}");
    assert_eq!(row["cells"][title.to_string()], "Order twelve chairs");
    assert_eq!(row["cells"][priority.to_string()], option("urgent"));
    assert_eq!(row["meta"]["number"], t["number"]);
    // Not by its name, and not an option that does not exist.
    for (bad, status) in [(json!("urgent"), 400), (json!(999_999), 422)] {
        assert_eq!(
            api_send(
                app,
                &w.ada,
                Method::PATCH,
                &one,
                json!({priority.to_string(): bad})
            )
            .await
            .0,
            status,
            "{bad}"
        );
    }
    // The page and the card show it as a chip in the option's colour.
    let (_, page) = get_text(app, &w.ada, &format!("/k/{id}")).await;
    assert!(
        page.contains("data-color=\"red\"") && page.contains("urgent"),
        "{page}"
    );
    // Ordinary people do not change the options of the ticket facet either.
    for (method, url, body) in [
        (
            Method::POST,
            format!("/api/columns/{priority}/choices"),
            json!({"label": "whenever"}),
        ),
        (
            Method::PATCH,
            format!("/api/choices/{}", option("low")),
            json!({"label": "lowest", "color": "gray"}),
        ),
        (
            Method::DELETE,
            format!("/api/choices/{}", option("low")),
            json!(null),
        ),
    ] {
        let (s, _) = api_send(app, &w.ada, method.clone(), &url, body).await;
        // Not a column of a table the caller may change: not found, or refused.
        assert!(s == 403 || s == 404 || s == 422, "{method} {url}: {s}");
    }

    // The assignee is a person: offered by the lookup, stored as a relation, kept as an edge.
    let (_, people) = api_get(
        app,
        &w.ada,
        &format!("/api/tables/{}/lookup?column={assignee}&q=bo", w.space),
    )
    .await;
    assert_eq!(people.as_array().unwrap().len(), 1);
    assert_eq!(people[0]["title"], "bob");
    let (s, row) = api_send(
        app,
        &w.ada,
        Method::PATCH,
        &one,
        json!({assignee.to_string(): w.bob_id}),
    )
    .await;
    assert_eq!(s, 200, "{row}");
    assert_eq!(
        row["relations"][assignee.to_string()],
        json!([{"id": w.bob_id, "title": "bob", "access": true}])
    );
    // A ticket has one assignee.
    let (s, body) = api_send(
        app,
        &w.ada,
        Method::PATCH,
        &one,
        json!({assignee.to_string(): [w.bob_id, w.ada_id]}),
    )
    .await;
    assert_eq!(s, 422, "{body}");
    assert!(
        body.to_string().contains("Assignee holds one link"),
        "{body}"
    );
    let mut owner = app.owner().await;
    let edges: Vec<(Uuid, String)> =
        sqlx::query_as("select dst, kind from edge where src = $1 and src_column = $2")
            .bind(id)
            .bind(assignee as i32)
            .fetch_all(&mut owner)
            .await
            .unwrap();
    assert_eq!(
        edges,
        vec![(w.bob_id, "relation".to_string())],
        "the assignee is an edge of the ticket, and the only one of that column"
    );
    // The assignee is told, the one who assigned is not.
    let told: Vec<(Uuid, String)> =
        sqlx::query_as("select principal_id, kind from notification where object_id = $1")
            .bind(id)
            .fetch_all(&mut owner)
            .await
            .unwrap();
    assert_eq!(told, vec![(w.bob_id, "assigned".to_string())]);
    // A group, or something that is no principal, is not an assignee.
    let everyone: Uuid = app
        .as_master(
            "select object_id from principal where kind = 'group' limit 1",
            &[],
        )
        .await;
    assert_eq!(
        api_send(
            app,
            &w.ada,
            Method::PATCH,
            &one,
            json!({assignee.to_string(): everyone})
        )
        .await
        .0,
        422
    );
    assert_eq!(
        api_send(
            app,
            &w.ada,
            Method::PATCH,
            &one,
            json!({assignee.to_string(): w.space})
        )
        .await
        .0,
        422
    );

    // "My tickets" lists it for Bob, not for Ada; a reader cannot edit it.
    let (s, mine) = get_text(app, &w.bob, "/my/tickets").await;
    assert_eq!(s, 200);
    assert!(mine.contains("Order twelve chairs"), "{mine}");
    let (_, mine) = get_text(app, &w.ada, "/my/tickets").await;
    assert!(mine.contains("Nothing is assigned to you"));
    assert_eq!(
        api_send(
            app,
            &w.bob,
            Method::PATCH,
            &one,
            json!({priority.to_string(): option("low")})
        )
        .await
        .0,
        403
    );
    // Taking the assignee away empties "My tickets" again; setting it back fills it.
    let (s, row) = api_send(
        app,
        &w.ada,
        Method::PATCH,
        &one,
        json!({assignee.to_string(): []}),
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(row["relations"][assignee.to_string()], json!([]));
    let (_, mine) = get_text(app, &w.bob, "/my/tickets").await;
    assert!(mine.contains("Nothing is assigned to you"), "{mine}");
    let (s, _) = api_send(
        app,
        &w.ada,
        Method::PATCH,
        &one,
        json!({assignee.to_string(): [w.bob_id]}),
    )
    .await;
    assert_eq!(s, 200);
    let (_, mine) = get_text(app, &w.bob, "/my/tickets").await;
    assert!(
        mine.contains("Order twelve chairs") && mine.contains("urgent"),
        "{mine}"
    );

    // Rights: the grid of another space does not list it; a stranger sees nothing at all.
    let other = create_node(app, &w.ada, home(app).await, "space").await;
    let (_, list) = api_get(app, &w.ada, &format!("/api/tables/{other}/rows")).await;
    assert_eq!(list["data"].as_array().unwrap().len(), 0);
    assert_eq!(
        api_get(app, &w.ada, &format!("/api/tables/{other}/rows/{id}"))
            .await
            .0,
        404
    );
    let (_, list) = api_get(app, &w.ada, &rows).await;
    assert_eq!(list["data"].as_array().unwrap().len(), 1);
    for path in [
        format!("/k/{id}"),
        format!("/k/{id}?panel=1"),
        one.clone(),
        rows.clone(),
        format!("/s/{}?tab=tickets", w.space),
    ] {
        assert_eq!(get_text(app, &w.cy, &path).await.0, 404, "{path}");
    }
    // The space page has the tab, the board and the grid.
    let (_, tab) = get_text(app, &w.ada, &format!("/s/{}?tab=tickets", w.space)).await;
    assert!(tab.contains("data-renderer=\"board\"") && tab.contains("data-view"));
    let (_, tab) = get_text(
        app,
        &w.ada,
        &format!("/s/{}?tab=tickets&view=grid", w.space),
    )
    .await;
    assert!(tab.contains("data-grid") && tab.contains(&format!("data-table=\"{}\"", w.space)));

    // A deleted ticket leaves the lists.
    let r = w
        .ada
        .post(app.url(&format!("/ui/nodes/{id}/delete")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(get_text(app, &w.ada, &format!("/k/{id}")).await.0, 404);
    let (_, list) = api_get(app, &w.ada, &rows).await;
    assert_eq!(list["data"].as_array().unwrap().len(), 0);
    let _ = w.ada_id;
    w.app.stop().await;
}
