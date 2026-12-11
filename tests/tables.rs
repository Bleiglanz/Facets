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
    // A relation cell is a list of its targets, also when it holds one at most.
    assert_eq!(
        row["relations"][client.to_string()],
        json!([{"id": acme, "title": "Acme GmbH", "access": true}])
    );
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
    assert_eq!(row["relations"][client.to_string()], json!([]));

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
        &filters(json!([{"col": client, "op": "is_empty"}])),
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

/// The columns of a schema by name.
fn column<'a>(schema: &'a Value, name: &str) -> &'a Value {
    schema["columns"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["name"] == name)
        .unwrap_or_else(|| panic!("no column {name}"))
}

fn ids(v: &Value) -> Vec<String> {
    v.as_array()
        .unwrap_or_else(|| panic!("not a list: {v}"))
        .iter()
        .map(|x| x["id"].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn select_columns_hold_one_of_their_options() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let home = home(&app).await;
    let t = create_node(&app, &ada, home, "datatable").await;
    let columns = format!("/api/tables/{t}/columns");

    // A select column is created with its first options, in the order given.
    let (s, made) = api_send(
        &app,
        &ada,
        Method::POST,
        &columns,
        json!({"name": "Stage", "kind": "choice", "choices": [
            {"label": " Lead ", "color": "blue"}, {"label": "Won", "color": "green"}, {"label": "Lost"}]}),
    )
    .await;
    assert_eq!(s, 201, "{made}");
    let stage = made["id"].as_i64().unwrap();
    for bad in [
        json!({"name": "Bad", "kind": "choice", "choices": [{"label": "x", "color": "mauve"}]}),
        json!({"name": "Bad", "kind": "choice", "choices": [{"label": "  "}]}),
    ] {
        let (s, _) = api_send(&app, &ada, Method::POST, &columns, bad.clone()).await;
        assert!(s == 400 || s == 422, "{bad}: {s}");
    }
    let schema_of = || async {
        api_get(&app, &ada, &format!("/api/tables/{t}/schema"))
            .await
            .1
    };
    let schema = schema_of().await;
    // A refused column leaves nothing behind.
    assert!(
        schema["columns"]
            .as_array()
            .unwrap()
            .iter()
            .all(|c| c["name"] != "Bad")
    );
    let options = column(&schema, "Stage")["choices"].clone();
    assert_eq!(column(&schema, "Stage")["kind"], "choice");
    assert_eq!(
        options
            .as_array()
            .unwrap()
            .iter()
            .map(|o| (o["label"].as_str().unwrap(), o["color"].as_str().unwrap()))
            .collect::<Vec<_>>(),
        vec![("Lead", "blue"), ("Won", "green"), ("Lost", "gray")]
    );
    let (lead, won, lost) = (
        options[0]["id"].as_i64().unwrap(),
        options[1]["id"].as_i64().unwrap(),
        options[2]["id"].as_i64().unwrap(),
    );
    let name = col(&schema, "Name");

    // Rows hold the id of an option, or nothing.
    let rows = format!("/api/tables/{t}/rows");
    let mut made = Vec::new();
    for (title, option) in [
        ("a", json!(won)),
        ("b", json!(lead)),
        ("c", json!(null)),
        ("d", json!(lost)),
    ] {
        let (s, row) = api_send(
            &app,
            &ada,
            Method::POST,
            &rows,
            json!({name.to_string(): title, stage.to_string(): option}),
        )
        .await;
        assert_eq!(s, 201, "{row}");
        assert_eq!(row["cells"][stage.to_string()], option);
        made.push(row["id"].as_str().unwrap().to_string());
    }
    let path = format!("{rows}/{}", made[2]);
    let (s, row) = api_send(
        &app,
        &ada,
        Method::PATCH,
        &path,
        json!({stage.to_string(): won}),
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(row["cells"][stage.to_string()], won);
    // Not an option of this column: its label, an unknown id, another kind of value.
    for bad in [json!("Won"), json!(999_999), json!(true), json!([won])] {
        let (s, body) = api_send(
            &app,
            &ada,
            Method::PATCH,
            &path,
            json!({stage.to_string(): bad}),
        )
        .await;
        assert!(s == 400 || s == 422, "{bad}: {s} {body}");
    }
    let (s, body) = api_send(
        &app,
        &ada,
        Method::PATCH,
        &path,
        json!({stage.to_string(): 999_999}),
    )
    .await;
    assert_eq!(s, 422);
    assert!(
        body.to_string()
            .contains("Stage is one of: Lead, Won, Lost"),
        "{body}"
    );
    let (_, row) = api_send(
        &app,
        &ada,
        Method::PATCH,
        &path,
        json!({stage.to_string(): null}),
    )
    .await;
    assert_eq!(row["cells"][stage.to_string()], json!(null));

    // Filters: is, is not (which includes the empty ones), is empty.
    let filters = |f: Value| format!("{rows}?filters={}", urlencode(&f.to_string()));
    let titles = |p: &Value| -> Vec<String> {
        p["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["cells"][name.to_string()].as_str().unwrap().to_string())
            .collect()
    };
    for (f, want) in [
        (json!([{"col": stage, "op": "is", "value": won}]), vec!["a"]),
        (
            json!([{"col": stage, "op": "is_not", "value": won}]),
            vec!["b", "c", "d"],
        ),
        (json!([{"col": stage, "op": "is_empty"}]), vec!["c"]),
    ] {
        let (s, p) = api_get(
            &app,
            &ada,
            &format!("{}&sort={name}&dir=asc", filters(f.clone())),
        )
        .await;
        assert_eq!(s, 200, "{f}");
        assert_eq!(titles(&p), want, "{f}");
    }
    let (s, _) = api_get(
        &app,
        &ada,
        &filters(json!([{"col": stage, "op": "contains", "value": "W"}])),
    )
    .await;
    assert_eq!(s, 400);

    // Sorting follows the order of the options, not their names or ids; empty cells last.
    let sorted = |dir: &'static str| {
        let url = format!("{rows}?sort={stage}&dir={dir}");
        let (app, ada) = (&app, &ada);
        async move { api_get(app, ada, &url).await.1 }
    };
    assert_eq!(titles(&sorted("asc").await), vec!["b", "a", "d", "c"]);
    let choices = format!("/api/columns/{stage}/choices");
    let (s, _) = api_send(
        &app,
        &ada,
        Method::POST,
        &format!("{choices}/order"),
        json!({"order": [lost, won, lead]}),
    )
    .await;
    assert_eq!(s, 204);
    assert_eq!(titles(&sorted("asc").await), vec!["d", "a", "b", "c"]);
    assert_eq!(titles(&sorted("desc").await), vec!["b", "a", "d", "c"]);
    let (s, listed) = api_get(&app, &ada, &choices).await;
    assert_eq!(s, 200);
    assert_eq!(
        listed
            .as_array()
            .unwrap()
            .iter()
            .map(|o| o["id"].as_i64().unwrap())
            .collect::<Vec<_>>(),
        vec![lost, won, lead]
    );
    let (s, _) = api_send(
        &app,
        &ada,
        Method::POST,
        &format!("{choices}/order"),
        json!({"order": [999_999]}),
    )
    .await;
    assert_eq!(s, 400);

    // Options are added, renamed and recoloured; rows keep their option through a rename.
    let (s, added) = api_send(
        &app,
        &ada,
        Method::POST,
        &choices,
        json!({"label": "Paused", "color": "amber"}),
    )
    .await;
    assert_eq!(s, 201);
    let paused = added["id"].as_i64().unwrap();
    assert_eq!(
        added,
        json!({"id": paused, "label": "Paused", "color": "amber"})
    );
    let (s, _) = api_send(
        &app,
        &ada,
        Method::PATCH,
        &format!("/api/choices/{won}"),
        json!({"label": "Closed won", "color": "teal"}),
    )
    .await;
    assert_eq!(s, 204);
    let schema = schema_of().await;
    assert_eq!(
        column(&schema, "Stage")["choices"],
        json!([
            {"id": lost, "label": "Lost", "color": "gray"},
            {"id": won, "label": "Closed won", "color": "teal"},
            {"id": lead, "label": "Lead", "color": "blue"},
            {"id": paused, "label": "Paused", "color": "amber"},
        ])
    );
    let (_, row) = api_get(&app, &ada, &format!("{rows}/{}", made[0])).await;
    assert_eq!(row["cells"][stage.to_string()], won);
    for bad in [
        json!({"label": "", "color": "red"}),
        json!({"label": "x", "color": "beige"}),
    ] {
        let (s, _) = api_send(
            &app,
            &ada,
            Method::PATCH,
            &format!("/api/choices/{won}"),
            bad.clone(),
        )
        .await;
        assert!(s == 400 || s == 422, "{bad}");
    }

    // An option that rows hold is not removed, and the answer says how many hold it.
    let (s, body) = api_send(
        &app,
        &ada,
        Method::DELETE,
        &format!("/api/choices/{won}"),
        json!(null),
    )
    .await;
    assert_eq!(s, 422);
    assert!(body.to_string().contains("in use by 1 row"), "{body}");
    let (s, _) = api_send(
        &app,
        &ada,
        Method::DELETE,
        &format!("/api/choices/{paused}"),
        json!(null),
    )
    .await;
    assert_eq!(s, 204);
    let (s, _) = api_send(
        &app,
        &ada,
        Method::DELETE,
        &format!("/api/choices/{paused}"),
        json!(null),
    )
    .await;
    assert_eq!(s, 404);
    assert_eq!(
        column(&schema_of().await, "Stage")["choices"]
            .as_array()
            .unwrap()
            .len(),
        3
    );

    // The row page shows the option as a chip in its colour.
    let (_, html) = get_text(&app, &ada, &format!("/t/{t}/r/{}", made[0])).await;
    assert!(
        html.contains("data-choice")
            && html.contains("data-color=\"teal\"")
            && html.contains("Closed won"),
        "{html}"
    );

    // Someone who may only read the table sees the options and changes none of them.
    app.create_user("bea", "bea-password-1").await;
    let bea = app.login("bea", "bea-password-1").await;
    let me: Uuid = app
        .as_master("select object_id from principal where name = 'ada'", &[])
        .await;
    let everyone: Uuid = app
        .as_master(
            "select object_id from principal where name = 'everyone'",
            &[],
        )
        .await;
    app.exec_as(
        me,
        &[
            ("select acl_override($1)", &[t]),
            ("select acl_set_inherits($1, false)", &[t]),
            ("select acl_grant($1, $2, 1)", &[t, everyone]),
        ],
    )
    .await;
    assert_eq!(api_get(&app, &bea, &choices).await.0, 200);
    for (method, url, body) in [
        (Method::POST, choices.clone(), json!({"label": "Mine"})),
        (
            Method::POST,
            format!("{choices}/order"),
            json!({"order": [lead]}),
        ),
        (
            Method::PATCH,
            format!("/api/choices/{lead}"),
            json!({"label": "Mine", "color": "red"}),
        ),
        (Method::DELETE, format!("/api/choices/{lead}"), json!(null)),
    ] {
        let (s, _) = api_send(&app, &bea, method.clone(), &url, body).await;
        assert_eq!(s, 403, "{method} {url}");
    }
    assert_eq!(
        column(&schema_of().await, "Stage")["choices"][2]["label"],
        "Lead"
    );
    app.stop().await;
}

#[tokio::test]
async fn relation_columns_hold_one_target_or_an_ordered_list() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let home = home(&app).await;
    let companies = seed_table(&app, "Companies").await;
    let t = create_node(&app, &ada, home, "datatable").await;
    let columns = format!("/api/tables/{t}/columns");
    for (name, multi) in [("Client", false), ("Partners", true)] {
        let (s, _) = api_send(
            &app,
            &ada,
            Method::POST,
            &columns,
            json!({"name": name, "kind": "relation", "target": companies, "multi": multi}),
        )
        .await;
        assert_eq!(s, 201);
    }
    let (_, schema) = api_get(&app, &ada, &format!("/api/tables/{t}/schema")).await;
    let (name, client, partners) = (
        col(&schema, "Name"),
        col(&schema, "Client"),
        col(&schema, "Partners"),
    );
    assert_eq!(column(&schema, "Client")["multi"], false);
    assert_eq!(column(&schema, "Partners")["multi"], true);

    // Three more companies to link to.
    let company_name = {
        let (_, s) = api_get(&app, &ada, &format!("/api/tables/{companies}/schema")).await;
        col(&s, "Name")
    };
    for n in ["Initech", "Umbrella", "Hooli"] {
        let (s, _) = api_send(
            &app,
            &ada,
            Method::POST,
            &format!("/api/tables/{companies}/rows"),
            json!({company_name.to_string(): n}),
        )
        .await;
        assert_eq!(s, 201);
    }
    let (_, cands) = api_get(
        &app,
        &ada,
        &format!("/api/tables/{t}/lookup?column={partners}&q="),
    )
    .await;
    let id_of = |title: &str| -> String {
        cands
            .as_array()
            .unwrap()
            .iter()
            .find(|c| c["title"] == title)
            .unwrap_or_else(|| panic!("{title}: {cands}"))["id"]
            .as_str()
            .unwrap()
            .to_string()
    };
    let (acme, globex, initech, umbrella, hooli) = (
        id_of("Acme GmbH"),
        id_of("Globex AG"),
        id_of("Initech"),
        id_of("Umbrella"),
        id_of("Hooli"),
    );

    // A new row takes a list, in the order given; duplicates count once.
    let rows = format!("/api/tables/{t}/rows");
    let (s, row) = api_send(
        &app,
        &ada,
        Method::POST,
        &rows,
        json!({name.to_string(): "one", client.to_string(): [acme], partners.to_string(): [hooli, acme, hooli, globex]}),
    )
    .await;
    assert_eq!(s, 201, "{row}");
    let one = row["id"].as_str().unwrap().to_string();
    assert_eq!(
        ids(&row["relations"][partners.to_string()]),
        vec![hooli.clone(), acme.clone(), globex.clone()]
    );
    assert_eq!(row["relations"][partners.to_string()][0]["title"], "Hooli");
    assert_eq!(
        ids(&row["relations"][client.to_string()]),
        vec![acme.clone()]
    );
    // Relation and file cells are not among the plain cells.
    assert!(
        row["cells"].get(partners.to_string()).is_none()
            && row["cells"].get(client.to_string()).is_none()
    );

    // The list is replaced as a whole: reordered, shortened, extended, emptied.
    let path = format!("{rows}/{one}");
    for list in [
        vec![globex.clone(), hooli.clone(), acme.clone()],
        vec![hooli.clone()],
        vec![
            initech.clone(),
            hooli.clone(),
            umbrella.clone(),
            acme.clone(),
        ],
        vec![],
        vec![umbrella.clone(), initech.clone()],
    ] {
        let (s, row) = api_send(
            &app,
            &ada,
            Method::PATCH,
            &path,
            json!({partners.to_string(): list}),
        )
        .await;
        assert_eq!(s, 200, "{row}");
        assert_eq!(ids(&row["relations"][partners.to_string()]), list);
        // What was read back is what a fresh read gives.
        let (_, again) = api_get(&app, &ada, &path).await;
        assert_eq!(ids(&again["relations"][partners.to_string()]), list);
    }
    // The other cell was not touched by any of this.
    let (_, row) = api_get(&app, &ada, &path).await;
    assert_eq!(
        ids(&row["relations"][client.to_string()]),
        vec![acme.clone()]
    );

    // A column for one target takes one id, a list of one, or nothing; never two.
    let (s, row) = api_send(
        &app,
        &ada,
        Method::PATCH,
        &path,
        json!({client.to_string(): globex}),
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(
        ids(&row["relations"][client.to_string()]),
        vec![globex.clone()]
    );
    let (s, body) = api_send(
        &app,
        &ada,
        Method::PATCH,
        &path,
        json!({client.to_string(): [acme, globex]}),
    )
    .await;
    assert_eq!(s, 422);
    assert!(body.to_string().contains("Client holds one link"), "{body}");
    let (_, row) = api_get(&app, &ada, &path).await;
    assert_eq!(
        ids(&row["relations"][client.to_string()]),
        vec![globex.clone()],
        "a refused change changes nothing"
    );

    // Targets that are no rows of the target table are refused, and so is the whole change.
    let stranger = Uuid::new_v4().to_string();
    for bad in [json!([umbrella, stranger]), json!([one]), json!([home])] {
        let (s, _) = api_send(
            &app,
            &ada,
            Method::PATCH,
            &path,
            json!({partners.to_string(): bad}),
        )
        .await;
        assert_eq!(s, 422, "{bad}");
    }
    for bad in [json!(["nope"]), json!(7), json!({"id": acme})] {
        let (s, _) = api_send(
            &app,
            &ada,
            Method::PATCH,
            &path,
            json!({partners.to_string(): bad}),
        )
        .await;
        assert_eq!(s, 400, "{bad}");
    }
    let (_, row) = api_get(&app, &ada, &path).await;
    assert_eq!(
        ids(&row["relations"][partners.to_string()]),
        vec![umbrella.clone(), initech.clone()]
    );

    // Three more rows for filters and sorting.
    for (title, c, p) in [
        ("two", json!([acme]), json!([acme, umbrella])),
        ("three", json!([]), json!([hooli])),
        ("four", json!(null), json!(null)),
    ] {
        let (s, _) = api_send(
            &app,
            &ada,
            Method::POST,
            &rows,
            json!({name.to_string(): title, client.to_string(): c, partners.to_string(): p}),
        )
        .await;
        assert_eq!(s, 201);
    }
    let titles = |p: &Value| -> Vec<String> {
        let mut v: Vec<String> = p["data"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["cells"][name.to_string()].as_str().unwrap().to_string())
            .collect();
        v.sort();
        v
    };
    let filters = |f: Value| format!("{rows}?filters={}", urlencode(&f.to_string()));
    for (f, want) in [
        (
            json!([{"col": partners, "op": "contains_any", "value": [umbrella, hooli]}]),
            vec!["one", "three", "two"],
        ),
        (
            json!([{"col": partners, "op": "contains_all", "value": [umbrella, acme]}]),
            vec!["two"],
        ),
        (
            json!([{"col": partners, "op": "contains_all", "value": [umbrella, initech, acme]}]),
            vec![],
        ),
        (
            json!([{"col": partners, "op": "contains_any", "value": umbrella}]),
            vec!["one", "two"],
        ),
        (json!([{"col": partners, "op": "is_empty"}]), vec!["four"]),
        (
            json!([{"col": client, "op": "is_empty"}]),
            vec!["four", "three"],
        ),
        (
            json!([{"col": client, "op": "contains_any", "value": [acme, globex]}]),
            vec!["one", "two"],
        ),
        // Nothing contains any of nothing; everything contains all of nothing.
        (
            json!([{"col": partners, "op": "contains_any", "value": []}]),
            vec![],
        ),
        (
            json!([{"col": partners, "op": "contains_all", "value": []}]),
            vec!["four", "one", "three", "two"],
        ),
    ] {
        let (s, p) = api_get(&app, &ada, &filters(f.clone())).await;
        assert_eq!(s, 200, "{f}");
        assert_eq!(titles(&p), want, "{f}");
    }
    // The single-valued "is" of before is gone.
    let (s, _) = api_get(
        &app,
        &ada,
        &filters(json!([{"col": client, "op": "is", "value": acme}])),
    )
    .await;
    assert_eq!(s, 400);

    // A relation sorts by the title of its first target; rows without one come last.
    let (_, p) = api_get(&app, &ada, &format!("{rows}?sort={partners}&dir=asc")).await;
    let order: Vec<&str> = p["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["cells"][name.to_string()].as_str().unwrap())
        .collect();
    assert_eq!(order, vec!["two", "three", "one", "four"]);

    // A deleted target leaves the cell: it is listed as not readable, and comes back with
    // the row when that is restored.
    let (s, _) = api_send(
        &app,
        &ada,
        Method::DELETE,
        &format!("/api/tables/{companies}/rows/{umbrella}"),
        json!(null),
    )
    .await;
    assert_eq!(s, 204);
    let (_, row) = api_get(&app, &ada, &path).await;
    assert_eq!(
        row["relations"][partners.to_string()],
        json!([{"id": umbrella, "title": null, "access": false}, {"id": initech, "title": "Initech", "access": true}])
    );
    let (_, p) = api_get(
        &app,
        &ada,
        &filters(json!([{"col": partners, "op": "is_empty"}])),
    )
    .await;
    assert_eq!(titles(&p), vec!["four"]);

    // The row page lists the targets as chips, in order, each a link to its row.
    let (_, html) = get_text(&app, &ada, &format!("/t/{t}/r/{one}")).await;
    assert!(
        html.contains("data-multi") && html.contains("No access"),
        "{html}"
    );
    let at = |needle: &str| {
        html.find(needle)
            .unwrap_or_else(|| panic!("{needle} not in the page"))
    };
    assert!(at("No access") < at(&format!("/t/{companies}/r/{initech}")));

    // The column cannot be turned into a file column or made single by the API: there is
    // no such request. Deleting it takes its links with it.
    let (s, _) = api_send(
        &app,
        &ada,
        Method::DELETE,
        &format!("/api/columns/{partners}"),
        json!(null),
    )
    .await;
    assert_eq!(s, 204);
    let (_, row) = api_get(&app, &ada, &path).await;
    assert!(row["relations"].get(partners.to_string()).is_none());
    assert_eq!(ids(&row["relations"][client.to_string()]), vec![globex]);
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
        .flat_map(|r| r["relations"][&company].as_array().unwrap())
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
