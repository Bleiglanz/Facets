//! Views: the query specification against known data, its refusals, saved views, and what
//! two people with different rights get from the same view.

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

async fn query(app: &TestApp, c: &reqwest::Client, body: Value) -> (u16, Value) {
    let (s, v) = api_send(app, c, Method::POST, "/api/views/query", body).await;
    (s.as_u16(), v)
}

struct World {
    app: TestApp,
    ada: reqwest::Client,
    bob: reqwest::Client,
    ada_id: Uuid,
    table: Uuid,
    rows: Vec<Uuid>,
    name: i64,
    amount: i64,
    day: i64,
    done: i64,
    kind: i64,
    client: i64,
    acme: Uuid,
}

/// A table of five orders:
///
/// | Name   | Amount | Day        | Done | Kind  | Client |
/// | Alpha  | 10     | 2026-03-02 | yes  | parts | Acme   |
/// | Bravo  | 20     | 2026-03-09 | no   | parts | Acme   |
/// | Charlie| 30     | 2026-03-09 | no   | work  |        |
/// | Delta  | 40     | 2026-04-01 | yes  | work  | Globex |
/// | Echo   |        |            | no   |       |        |
async fn world() -> World {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let home = home(&app).await;
    let clients = create_node(&app, &ada, home, "datatable").await;
    let (_, cs) = api_get(&app, &ada, &format!("/api/tables/{clients}/schema")).await;
    let cname = col(&cs, "Name");
    let mut cl = Vec::new();
    for n in ["Acme", "Globex"] {
        let (_, r) = api_send(
            &app,
            &ada,
            Method::POST,
            &format!("/api/tables/{clients}/rows"),
            json!({cname.to_string(): n}),
        )
        .await;
        cl.push(r["id"].as_str().unwrap().parse::<Uuid>().unwrap());
    }
    let table = create_node(&app, &ada, home, "datatable").await;
    for (n, k) in [
        ("Amount", "integer"),
        ("Day", "date"),
        ("Done", "boolean"),
        ("Kind", "text"),
    ] {
        let (s, _) = api_send(
            &app,
            &ada,
            Method::POST,
            &format!("/api/tables/{table}/columns"),
            json!({"name": n, "kind": k}),
        )
        .await;
        assert_eq!(s, 201);
    }
    let (s, _) = api_send(
        &app,
        &ada,
        Method::POST,
        &format!("/api/tables/{table}/columns"),
        json!({"name": "Client", "kind": "relation", "target": clients}),
    )
    .await;
    assert_eq!(s, 201);
    let (_, schema) = api_get(&app, &ada, &format!("/api/tables/{table}/schema")).await;
    let (name, amount, day, done, kind, client) = (
        col(&schema, "Name"),
        col(&schema, "Amount"),
        col(&schema, "Day"),
        col(&schema, "Done"),
        col(&schema, "Kind"),
        col(&schema, "Client"),
    );
    let data = [
        json!({name.to_string(): "Alpha", amount.to_string(): 10, day.to_string(): "2026-03-02", done.to_string(): true, kind.to_string(): "parts", client.to_string(): cl[0]}),
        json!({name.to_string(): "Bravo", amount.to_string(): 20, day.to_string(): "2026-03-09", done.to_string(): false, kind.to_string(): "parts", client.to_string(): cl[0]}),
        json!({name.to_string(): "Charlie", amount.to_string(): 30, day.to_string(): "2026-03-09", done.to_string(): false, kind.to_string(): "work"}),
        json!({name.to_string(): "Delta", amount.to_string(): 40, day.to_string(): "2026-04-01", done.to_string(): true, kind.to_string(): "work", client.to_string(): cl[1]}),
        json!({name.to_string(): "Echo"}),
    ];
    let mut rows = Vec::new();
    for d in data {
        let (s, r) = api_send(
            &app,
            &ada,
            Method::POST,
            &format!("/api/tables/{table}/rows"),
            d,
        )
        .await;
        assert_eq!(s, 201, "{r}");
        rows.push(r["id"].as_str().unwrap().parse::<Uuid>().unwrap());
    }
    World {
        app,
        ada,
        bob,
        ada_id,
        table,
        rows,
        name,
        amount,
        day,
        done,
        kind,
        client,
        acme: cl[0],
    }
}

/// The names of the rows a grid query returns, in order.
async fn names(w: &World, config: Value) -> Vec<String> {
    let (s, v) = query(
        &w.app,
        &w.ada,
        json!({"source": w.table, "renderer": "grid", "config": config}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    v["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["cells"][w.name.to_string()].as_str().unwrap().to_string())
        .collect()
}

#[tokio::test]
async fn every_filter_operator_and_sort_against_known_data() {
    let w = world().await;
    let by_name = json!([{"column": w.name}]);
    let f = |filters: Value| json!({"filters": filters, "sorts": by_name});
    let cases: Vec<(Value, &[&str])> = vec![
        // text
        (
            json!([{"column": w.name, "op": "contains", "value": "RA"}]),
            &["Bravo"],
        ),
        (
            json!([{"column": w.kind, "op": "equals", "value": "work"}]),
            &["Charlie", "Delta"],
        ),
        (json!([{"column": w.kind, "op": "empty"}]), &["Echo"]),
        // numbers
        (
            json!([{"column": w.amount, "op": "=", "value": 20}]),
            &["Bravo"],
        ),
        (
            json!([{"column": w.amount, "op": "<", "value": 20}]),
            &["Alpha"],
        ),
        (
            json!([{"column": w.amount, "op": ">", "value": 20}]),
            &["Charlie", "Delta"],
        ),
        (
            json!([{"column": w.amount, "op": "between", "value": 20, "value2": 30}]),
            &["Bravo", "Charlie"],
        ),
        // dates
        (
            json!([{"column": w.day, "op": "=", "value": "2026-03-09"}]),
            &["Bravo", "Charlie"],
        ),
        (
            json!([{"column": w.day, "op": "<", "value": "2026-03-09"}]),
            &["Alpha"],
        ),
        (
            json!([{"column": w.day, "op": ">", "value": "2026-03-09"}]),
            &["Delta"],
        ),
        (
            json!([{"column": w.day, "op": "between", "value": "2026-03-01", "value2": "2026-03-31"}]),
            &["Alpha", "Bravo", "Charlie"],
        ),
        // checkbox: unchecked includes never set
        (
            json!([{"column": w.done, "op": "is", "value": true}]),
            &["Alpha", "Delta"],
        ),
        (
            json!([{"column": w.done, "op": "is", "value": false}]),
            &["Bravo", "Charlie", "Echo"],
        ),
        // relation: any of some targets, all of them, or none at all
        (
            json!([{"column": w.client, "op": "contains_any", "value": [w.acme]}]),
            &["Alpha", "Bravo"],
        ),
        (
            json!([{"column": w.client, "op": "contains_all", "value": [w.acme]}]),
            &["Alpha", "Bravo"],
        ),
        (
            json!([{"column": w.client, "op": "is_empty"}]),
            &["Charlie", "Echo"],
        ),
        // several filters narrow together
        (
            json!([{"column": w.kind, "op": "equals", "value": "parts"}, {"column": w.done, "op": "is", "value": false}]),
            &["Bravo"],
        ),
        // pseudo-columns
        (
            json!([{"column": "created_at", "op": ">", "value": "2000-01-01T00:00:00Z"}]),
            &["Alpha", "Bravo", "Charlie", "Delta", "Echo"],
        ),
        (
            json!([{"column": "created_at", "op": "<", "value": "2000-01-01T00:00:00Z"}]),
            &[],
        ),
    ];
    for (filters, expect) in cases {
        assert_eq!(names(&w, f(filters.clone())).await, *expect, "{filters}");
    }

    // Sorts: one, descending, empty values last either way, and a second sort breaking ties.
    assert_eq!(
        names(&w, json!({"sorts": [{"column": w.amount, "dir": "desc"}]})).await,
        ["Delta", "Charlie", "Bravo", "Alpha", "Echo"]
    );
    assert_eq!(
        names(&w, json!({"sorts": [{"column": w.amount}]})).await,
        ["Alpha", "Bravo", "Charlie", "Delta", "Echo"]
    );
    assert_eq!(
        names(&w, json!({"sorts": [{"column": w.kind, "dir": "desc"}, {"column": w.amount, "dir": "desc"}]})).await,
        ["Delta", "Charlie", "Bravo", "Alpha", "Echo"]
    );
    assert_eq!(
        names(
            &w,
            json!({"sorts": [{"column": w.day}, {"column": w.name, "dir": "desc"}]})
        )
        .await,
        ["Alpha", "Charlie", "Bravo", "Delta", "Echo"]
    );
    // A relation sorts by the title of its target.
    assert_eq!(
        names(
            &w,
            json!({"sorts": [{"column": w.client, "dir": "desc"}, {"column": w.name}]})
        )
        .await[..3],
        ["Delta", "Alpha", "Bravo"]
    );
    // The rows endpoint of the grid takes the same sorts and filters.
    let (_, p) = api_get(
        &w.app,
        &w.ada,
        &format!(
            "/api/tables/{}/rows?sorts=%5B%7B%22column%22%3A{}%2C%22dir%22%3A%22desc%22%7D%5D&filters=%5B%7B%22column%22%3A{}%2C%22op%22%3A%22%3E%22%2C%22value%22%3A10%7D%5D",
            w.table, w.amount, w.amount
        ),
    )
    .await;
    assert_eq!(p["last_row"], 3);
    assert_eq!(p["data"][0]["cells"][w.name.to_string()], "Delta");
    w.app.stop().await;
}

#[tokio::test]
async fn group_by_calendar_and_every_aggregate() {
    let w = world().await;
    let app = &w.app;
    let q = |renderer: &str, config: Value| {
        query(
            app,
            &w.ada,
            json!({"source": w.table, "renderer": renderer, "config": config}),
        )
    };

    // Board by a text column: one group for no value, then the values in order.
    let (s, b) = q("board", json!({"group_by": w.kind})).await;
    assert_eq!(s, 200, "{b}");
    let keys: Vec<_> = b["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["key"].clone())
        .collect();
    assert_eq!(keys, [json!(null), json!("parts"), json!("work")]);
    assert_eq!(b["rows"].as_array().unwrap().len(), 5);
    assert_eq!(b["incomplete"], false);
    // By a checkbox and by a relation.
    let (_, b) = q("board", json!({"group_by": w.done})).await;
    assert_eq!(b["groups"].as_array().unwrap().len(), 2);
    let (_, b) = q(
        "board",
        json!({"group_by": w.client, "filters": [{"column": w.amount, "op": ">", "value": 0}]}),
    )
    .await;
    let labels: Vec<_> = b["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| g["label"].as_str().unwrap().to_string())
        .collect();
    assert_eq!(labels, ["No client", "Acme", "Globex"]);
    assert_eq!(b["rows"].as_array().unwrap().len(), 4);

    // Calendar: the rows of March by the date column, in date order.
    let (s, c) = query(app, &w.ada, json!({"source": w.table, "renderer": "calendar", "config": {"date": w.day}, "from": "2026-03-01", "to": "2026-03-31"})).await;
    assert_eq!(s, 200, "{c}");
    let days: Vec<_> = c["rows"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["cells"][w.day.to_string()].as_str().unwrap().to_string())
        .collect();
    assert_eq!(days, ["2026-03-02", "2026-03-09", "2026-03-09"]);
    assert_eq!(
        query(
            app,
            &w.ada,
            json!({"source": w.table, "renderer": "calendar", "config": {"date": w.day}})
        )
        .await
        .0,
        400
    );
    assert_eq!(query(app, &w.ada, json!({"source": w.table, "renderer": "calendar", "config": {"date": w.day}, "from": "2026-01-01", "to": "2026-12-31"})).await.0, 400);

    // Charts: every aggregate by kind. Echo has neither a kind nor an amount.
    let chart = |agg: &str| {
        let y = if agg == "count" {
            json!({"agg": "count"})
        } else {
            json!({"agg": agg, "column": w.amount})
        };
        q(
            "chart",
            json!({"chart": {"type": "bar", "x": w.kind, "y": y}}),
        )
    };
    for (agg, expect) in [
        ("count", json!([2.0, 2.0, 1.0])),
        ("sum", json!([30.0, 70.0, null])),
        ("avg", json!([15.0, 35.0, null])),
        ("min", json!([10.0, 30.0, null])),
        ("max", json!([20.0, 40.0, null])),
    ] {
        let (s, c) = chart(agg).await;
        assert_eq!(s, 200, "{c}");
        assert_eq!(c["labels"], json!(["parts", "work", "(empty)"]), "{agg}");
        assert_eq!(c["series"][0]["data"], expect, "{agg}");
    }
    // By a relation, a checkbox and a date; with a filter; with a series.
    let (_, c) = q(
        "chart",
        json!({"chart": {"type": "pie", "x": w.client, "y": {"agg": "sum", "column": w.amount}}}),
    )
    .await;
    assert_eq!(c["labels"], json!(["Acme", "Globex", "(empty)"]));
    assert_eq!(c["series"][0]["data"], json!([30.0, 40.0, 30.0]));
    let (_, c) = q("chart", json!({"chart": {"type": "line", "x": w.day}, "filters": [{"column": w.done, "op": "is", "value": false}]})).await;
    assert_eq!(c["labels"], json!(["2026-03-09", "(empty)"]));
    assert_eq!(c["series"][0]["data"], json!([2.0, 1.0]));
    let (_, c) = q("chart", json!({"chart": {"type": "bar", "x": w.kind, "series": w.done, "y": {"agg": "sum", "column": w.amount}},
                                  "filters": [{"column": w.kind, "op": "contains", "value": "a"}]})).await;
    assert_eq!(c["labels"], json!(["parts"]));
    let series: Vec<_> = c["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| {
            (
                s["name"].as_str().unwrap().to_string(),
                s["data"][0].as_f64().unwrap(),
            )
        })
        .collect();
    assert_eq!(
        series,
        [("No".to_string(), 20.0), ("Yes".to_string(), 10.0)]
    );
    // The single number.
    let (_, c) = q(
        "chart",
        json!({"chart": {"type": "number", "y": {"agg": "sum", "column": w.amount}}}),
    )
    .await;
    assert_eq!(c["value"], 100.0);
    assert_eq!(c["rows"], 5);
    let (_, c) = q("chart", json!({"chart": {"type": "number"}, "filters": [{"column": w.done, "op": "is", "value": true}]})).await;
    assert_eq!(c["value"], 2.0);
    w.app.stop().await;
}

#[tokio::test]
async fn invalid_specifications_are_refused_and_identifiers_never_reach_sql() {
    let w = world().await;
    let app = &w.app;
    // A column of another table.
    let other = create_node(app, &w.ada, home(app).await, "datatable").await;
    let (_, os) = api_get(app, &w.ada, &format!("/api/tables/{other}/schema")).await;
    let foreign = col(&os, "Name");
    let bad = [
        json!({"filters": [{"column": foreign, "op": "contains", "value": "x"}]}),
        json!({"filters": [{"column": 999_999, "op": "contains", "value": "x"}]}),
        json!({"filters": [{"column": w.amount, "op": "contains", "value": "1"}]}),
        json!({"filters": [{"column": w.name, "op": ">", "value": "a"}]}),
        json!({"filters": [{"column": w.name, "op": "contains\" or 1=1 --", "value": "a"}]}),
        json!({"filters": [{"column": "c_1\" is not null or \"x", "op": "contains", "value": "a"}]}),
        json!({"filters": [{"column": w.amount, "op": "=", "value": "1; drop table object"}]}),
        json!({"sorts": [{"column": foreign}]}),
        json!({"sorts": [{"column": "name; select pg_sleep(5)"}]}),
        json!({"sorts": [{"column": w.name, "dir": "asc; select 1"}]}),
        json!({"columns": [foreign]}),
        json!({"group_by": w.amount}),
        json!({"group_by": foreign}),
        json!({"date": w.name}),
        json!({"chart": {"type": "bar", "x": foreign}}),
        json!({"chart": {"type": "bar", "x": w.kind, "y": {"agg": "sum", "column": w.name}}}),
        json!({"chart": {"type": "bar", "x": w.kind, "y": {"agg": "sum(1); select", "column": w.amount}}}),
        json!({"chart": {"type": "bar", "x": w.kind, "series": "object.acl_id"}}),
        json!({"where": "1=1"}),
    ];
    for config in bad {
        for renderer in ["grid", "board", "chart"] {
            let (s, v) = query(
                app,
                &w.ada,
                json!({"source": w.table, "renderer": renderer, "config": config}),
            )
            .await;
            assert_eq!(s, 422, "{renderer} {config} {v}");
        }
        // Nor can it be saved.
        let (s, _) = api_send(
            app,
            &w.ada,
            Method::POST,
            "/ui/views",
            json!({"source": w.table, "name": "Bad", "renderer": "grid", "config": config}),
        )
        .await;
        assert_eq!(s.as_u16(), 422, "{config}");
    }
    // Text with quotes is a value, bound, and matches nothing.
    let (s, v) = query(
        app,
        &w.ada,
        json!({"source": w.table, "renderer": "grid",
        "config": {"filters": [{"column": w.name, "op": "equals", "value": "x' or '1'='1"}]}}),
    )
    .await;
    assert_eq!(s, 200);
    assert_eq!(v["total"], 0);
    // Nothing happened to the data.
    let (_, v) = query(
        app,
        &w.ada,
        json!({"source": w.table, "renderer": "grid", "config": {}}),
    )
    .await;
    assert_eq!(v["total"], 5);
    // An unknown renderer, a source that is no table.
    assert_eq!(
        query(
            app,
            &w.ada,
            json!({"source": w.table, "renderer": "pivot", "config": {}})
        )
        .await
        .0,
        400
    );
    assert_eq!(
        query(
            app,
            &w.ada,
            json!({"source": w.rows[0], "renderer": "grid", "config": {}})
        )
        .await
        .0,
        404
    );
    w.app.stop().await;
}

#[tokio::test]
async fn two_people_with_different_rights_get_different_aggregates() {
    let w = world().await;
    let app = &w.app;
    // Ada hides Delta (40, work, Globex) from everyone else.
    app.restrict(w.ada_id, w.rows[3]).await;
    let config =
        json!({"chart": {"type": "bar", "x": w.kind, "y": {"agg": "sum", "column": w.amount}}});
    let (s, id) = api_send(
        app,
        &w.ada,
        Method::POST,
        "/ui/views",
        json!({"source": w.table, "name": "By kind", "renderer": "chart", "config": config}),
    )
    .await;
    assert_eq!(s, 201, "{id}");
    let view = id["id"].as_str().unwrap().to_string();
    assert_eq!(id["url"], format!("/t/{}?view={view}", w.table));

    let (s, a) = api_get(app, &w.ada, &format!("/api/views/{view}/data")).await;
    assert_eq!(s, 200, "{a}");
    assert_eq!(a["series"][0]["data"], json!([30.0, 70.0, null]));
    assert_eq!(a["incomplete"], false);
    assert_eq!(a["view"]["name"], "By kind");
    let (s, b) = api_get(app, &w.bob, &format!("/api/views/{view}/data")).await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(
        b["series"][0]["data"],
        json!([30.0, 30.0, null]),
        "Bob's sum leaves out the row he cannot see"
    );
    assert_eq!(b["incomplete"], true);
    // The same for the number, the board and the grid, asked ad hoc.
    let number = json!({"source": w.table, "renderer": "chart", "config": {"chart": {"type": "number", "y": {"agg": "sum", "column": w.amount}}}});
    assert_eq!(query(app, &w.ada, number.clone()).await.1["value"], 100.0);
    let (_, n) = query(app, &w.bob, number).await;
    assert_eq!(
        (n["value"].clone(), n["incomplete"].clone()),
        (json!(60.0), json!(true))
    );
    let board = json!({"source": w.table, "renderer": "board", "config": {"group_by": w.kind}});
    assert_eq!(query(app, &w.ada, board.clone()).await.1["total"], 5);
    let (_, bb) = query(app, &w.bob, board).await;
    assert_eq!(
        (bb["total"].clone(), bb["incomplete"].clone()),
        (json!(4), json!(true))
    );

    // Saving: the name and the working state; only with write on the view.
    let (s, v) = api_send(
        app,
        &w.ada,
        Method::POST,
        &format!("/ui/views/{view}"),
        json!({"name": "Totals", "config": {"chart": {"type": "pie", "x": w.kind}}}),
    )
    .await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(
        (v["name"].as_str(), v["config"]["chart"]["type"].as_str()),
        (Some("Totals"), Some("pie"))
    );
    let (s, _) = api_send(
        app,
        &w.ada,
        Method::POST,
        &format!("/ui/views/{view}"),
        json!({"name": "  "}),
    )
    .await;
    assert_eq!(s, 422);
    let (s, _) = api_send(
        app,
        &w.ada,
        Method::POST,
        &format!("/ui/views/{view}"),
        json!({"renderer": "pivot"}),
    )
    .await;
    assert_eq!(s, 400);

    // Bob may only read the table: he sees the view but cannot change it or add one.
    app.restrict(w.ada_id, w.table).await;
    let bob_id: Uuid = app
        .as_master("select object_id from principal where name = 'bob'", &[])
        .await;
    let r = w
        .ada
        .post(app.url(&format!("/ui/share/{}/grant", w.table)))
        .form(&[("principal", bob_id.to_string()), ("rights", "1".into())])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(
        api_get(app, &w.bob, &format!("/api/views/{view}/data"))
            .await
            .0,
        200
    );
    assert_eq!(
        api_send(
            app,
            &w.bob,
            Method::POST,
            &format!("/ui/views/{view}"),
            json!({"name": "Mine"})
        )
        .await
        .0,
        403
    );
    assert_eq!(
        api_send(
            app,
            &w.bob,
            Method::POST,
            "/ui/views",
            json!({"source": w.table, "name": "Mine", "renderer": "grid"})
        )
        .await
        .0,
        403
    );
    // The table page lists the view as a tab for both, and it is no page of the tree.
    for c in [&w.ada, &w.bob] {
        let (s, page) = get_text(app, c, &format!("/t/{}?view={view}", w.table)).await;
        assert_eq!(s, 200);
        assert!(
            page.contains("Totals") && page.contains(&format!("data-view-id=\"{view}\"")),
            "{page}"
        );
    }
    let (_, tree) = get_text(app, &w.ada, "/ui/tree/root").await;
    assert!(!tree.contains("Totals"));
    // Without any access the view does not exist.
    app.create_user("cy", "cy-password-12").await;
    let cy = app.login("cy", "cy-password-12").await;
    assert_eq!(
        api_get(app, &cy, &format!("/api/views/{view}/data"))
            .await
            .0,
        404
    );
    assert_eq!(
        query(
            app,
            &cy,
            json!({"source": w.table, "renderer": "grid", "config": {}})
        )
        .await
        .0,
        404
    );

    // A deleted view is gone from the tabs.
    let r = w
        .ada
        .post(app.url(&format!("/ui/nodes/{view}/delete")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    assert_eq!(
        api_get(app, &w.ada, &format!("/api/views/{view}/data"))
            .await
            .0,
        404
    );
    let (_, page) = get_text(app, &w.ada, &format!("/t/{}", w.table)).await;
    assert!(!page.contains("Totals"));
    w.app.stop().await;
}

#[tokio::test]
async fn ticket_views_group_by_state_with_the_moves_of_the_caller() {
    let w = world().await;
    let app = &w.app;
    let space = create_node(app, &w.ada, home(app).await, "space").await;
    // Bob may read the space, no more.
    app.restrict(w.ada_id, space).await;
    let bob_id: Uuid = app
        .as_master("select object_id from principal where name = 'bob'", &[])
        .await;
    let r = w
        .ada
        .post(app.url(&format!("/ui/share/{space}/grant")))
        .form(&[("principal", bob_id.to_string()), ("rights", "1".into())])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);
    let mut ids = Vec::new();
    for t in ["One", "Two", "Three"] {
        let r = w
            .ada
            .post(app.url("/ui/tickets"))
            .form(&[("container", space.to_string()), ("title", t.to_string())])
            .send()
            .await
            .unwrap();
        assert_eq!(r.status().as_u16(), 201);
        ids.push(
            r.json::<Value>().await.unwrap()["id"]
                .as_str()
                .unwrap()
                .to_string(),
        );
    }
    let r = w
        .ada
        .post(app.url(&format!("/ui/nodes/{}/state", ids[0])))
        .form(&[("state", "in progress")])
        .send()
        .await
        .unwrap();
    assert_eq!(r.status().as_u16(), 200);

    let (s, b) = query(
        app,
        &w.ada,
        json!({"source": space, "renderer": "board", "config": {"group_by": "state"}}),
    )
    .await;
    assert_eq!(s, 200, "{b}");
    let groups: Vec<_> = b["groups"]
        .as_array()
        .unwrap()
        .iter()
        .map(|g| {
            (
                g["key"].as_str().unwrap().to_string(),
                g["category"].as_str().unwrap().to_string(),
            )
        })
        .collect();
    assert_eq!(groups[0], ("open".to_string(), "open".to_string()));
    assert_eq!(
        groups.iter().map(|g| g.0.as_str()).collect::<Vec<_>>(),
        ["open", "in progress", "on hold", "closed"]
    );
    let one = b["rows"]
        .as_array()
        .unwrap()
        .iter()
        .find(|r| r["id"] == ids[0].as_str())
        .unwrap();
    assert_eq!(one["meta"]["state"], "in progress");
    assert_eq!(one["meta"]["to"], json!(["on hold", "closed"]));
    // A reader may move nothing.
    let (_, bb) = query(
        app,
        &w.bob,
        json!({"source": space, "renderer": "board", "config": {}}),
    )
    .await;
    assert!(
        bb["rows"]
            .as_array()
            .unwrap()
            .iter()
            .all(|r| r["meta"]["to"] == json!([])),
        "{bb}"
    );

    // Filter and chart by state; the schema names the states.
    let (_, g) = query(app, &w.ada, json!({"source": space, "renderer": "grid", "config": {"filters": [{"column": "state", "op": "is", "value": "open"}]}})).await;
    assert_eq!(g["total"], 2);
    let (_, g) = query(app, &w.ada, json!({"source": space, "renderer": "grid", "config": {"filters": [{"column": "state", "op": "is_not", "value": "open"}]}})).await;
    assert_eq!(g["total"], 1);
    let (_, c) = query(app, &w.ada, json!({"source": space, "renderer": "chart", "config": {"chart": {"type": "bar", "x": "state"}}})).await;
    assert_eq!(c["labels"], json!(["open", "in progress"]));
    assert_eq!(c["series"][0]["data"], json!([2.0, 1.0]));
    let (_, schema) = api_get(app, &w.ada, &format!("/api/tables/{space}/schema")).await;
    assert_eq!(schema["states"].as_array().unwrap().len(), 4);
    let (_, schema) = api_get(app, &w.ada, &format!("/api/tables/{}/schema", w.table)).await;
    assert_eq!(schema["states"], json!([]));

    // A saved ticket view belongs to the space's Tickets tab.
    let (s, v) = api_send(
        app,
        &w.ada,
        Method::POST,
        "/ui/views",
        json!({"source": space, "name": "Calendar", "renderer": "calendar"}),
    )
    .await;
    assert_eq!(s, 201, "{v}");
    let view = v["id"].as_str().unwrap();
    assert_eq!(v["url"], format!("/s/{space}?tab=tickets&view={view}"));
    let (_, page) = get_text(app, &w.ada, &format!("/s/{space}?tab=tickets&view={view}")).await;
    assert!(
        page.contains("data-renderer=\"calendar\"") && page.contains("Calendar"),
        "{page}"
    );
    // It is neither a page of the space nor a ticket.
    let (_, page) = get_text(app, &w.ada, &format!("/s/{space}")).await;
    assert!(page.contains("0 pages"), "{page}");
    let (_, g) = query(
        app,
        &w.ada,
        json!({"source": space, "renderer": "grid", "config": {}}),
    )
    .await;
    assert_eq!(g["total"], 3);
    w.app.stop().await;
}

#[tokio::test]
async fn boards_and_charts_by_a_select_column_and_cards_in_manual_order() {
    let app = TestApp::start().await;
    app.create_user("ada", "ada-password-1").await;
    app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let home = home(&app).await;
    let t = create_node(&app, &ada, home, "datatable").await;
    let columns = format!("/api/tables/{t}/columns");
    let (s, made) = api_send(
        &app,
        &ada,
        Method::POST,
        &columns,
        json!({"name": "Stage", "kind": "choice", "choices": [
            {"label": "Todo", "color": "gray"}, {"label": "Doing", "color": "amber"}, {"label": "Done", "color": "green"}]}),
    )
    .await;
    assert_eq!(s, 201);
    let stage = made["id"].as_i64().unwrap();
    let (s, made) = api_send(
        &app,
        &ada,
        Method::POST,
        &columns,
        json!({"name": "Watchers", "kind": "relation", "target": t, "multi": true}),
    )
    .await;
    assert_eq!(s, 201);
    let watchers = made["id"].as_i64().unwrap();
    let (_, schema) = api_get(&app, &ada, &format!("/api/tables/{t}/schema")).await;
    let cols = schema["columns"].as_array().unwrap();
    let name = cols.iter().find(|c| c["name"] == "Name").unwrap()["id"]
        .as_i64()
        .unwrap();
    let options = cols.iter().find(|c| c["id"] == stage).unwrap()["choices"].clone();
    let (todo, doing, done) = (
        options[0]["id"].as_i64().unwrap(),
        options[1]["id"].as_i64().unwrap(),
        options[2]["id"].as_i64().unwrap(),
    );
    let mut ids = Vec::new();
    for (title, option) in [
        ("a", json!(doing)),
        ("b", json!(todo)),
        ("c", json!(doing)),
        ("d", json!(null)),
        ("e", json!(doing)),
    ] {
        let (s, row) = api_send(
            &app,
            &ada,
            Method::POST,
            &format!("/api/tables/{t}/rows"),
            json!({name.to_string(): title, stage.to_string(): option}),
        )
        .await;
        assert_eq!(s, 201);
        ids.push(row["id"].as_str().unwrap().to_string());
    }
    let app_ref = &app;
    let q = |c: &reqwest::Client, renderer: &str, config: Value| {
        let c = c.clone();
        let body = json!({"source": t, "renderer": renderer, "config": config});
        async move { query(app_ref, &c, body).await }
    };

    // A new board of this table groups by the select column.
    let (s, view) = api_send(
        &app,
        &ada,
        Method::POST,
        "/ui/views",
        json!({"source": t, "renderer": "board", "name": "Stages"}),
    )
    .await;
    assert_eq!(s, 201, "{view}");
    let (s, saved) = api_get(
        &app,
        &ada,
        &format!("/api/views/{}/data", view["id"].as_str().unwrap()),
    )
    .await;
    assert_eq!(s, 200, "{saved}");
    assert_eq!(saved["group_by"], stage);

    // The board: a column for rows without an option, then every option in its order with
    // its colour, also the one no row has.
    let (s, b) = q(&ada, "board", json!({"group_by": stage})).await;
    assert_eq!(s, 200, "{b}");
    assert_eq!(
        b["groups"],
        json!([
            {"key": null, "label": "No stage", "category": null},
            {"key": todo.to_string(), "label": "Todo", "category": null, "color": "gray"},
            {"key": doing.to_string(), "label": "Doing", "category": null, "color": "amber"},
            {"key": done.to_string(), "label": "Done", "category": null, "color": "green"},
        ])
    );
    let cards = |b: &Value, option: i64| -> Vec<String> {
        b["rows"]
            .as_array()
            .unwrap()
            .iter()
            .filter(|r| r["cells"][stage.to_string()] == option)
            .map(|r| r["cells"][name.to_string()].as_str().unwrap().to_string())
            .collect()
    };
    // Without a manual order the cards stand in the order they were made.
    assert_eq!(cards(&b, doing), ["a", "c", "e"]);
    let position = |b: &Value, title: &str| -> f64 {
        b["rows"]
            .as_array()
            .unwrap()
            .iter()
            .find(|r| r["cells"][name.to_string()] == title)
            .unwrap()["meta"]["position"]
            .as_f64()
            .unwrap_or_else(|| panic!("no position for {title}: {b}"))
    };
    let reorder = |c: &reqwest::Client, id: &str, p: f64| {
        let r = c
            .post(app.url(&format!("/ui/nodes/{id}/reorder")))
            .form(&[("position", p.to_string())]);
        async move { r.send().await.unwrap().status().as_u16() }
    };

    // Dragging "e" between "a" and "c": the mean of their positions.
    let between = (position(&b, "a") + position(&b, "c")) / 2.0;
    assert_eq!(reorder(&ada, &ids[4], between).await, 204);
    let (_, b) = q(&ada, "board", json!({"group_by": stage})).await;
    assert_eq!(cards(&b, doing), ["a", "e", "c"]);
    // To the top: before the first.
    assert_eq!(reorder(&ada, &ids[2], position(&b, "a") - 1.0).await, 204);
    let (_, b) = q(&ada, "board", json!({"group_by": stage})).await;
    assert_eq!(cards(&b, doing), ["c", "a", "e"]);
    // The order is the object's own: everyone sees it, and the grid's default order (by
    // creation) is not changed by it.
    let (_, b2) = q(&bob, "board", json!({"group_by": stage})).await;
    assert_eq!(cards(&b2, doing), ["c", "a", "e"]);
    let (_, grid) = api_get(&app, &ada, &format!("/api/tables/{t}/rows")).await;
    let in_grid: Vec<_> = grid["data"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["cells"][name.to_string()].as_str().unwrap().to_string())
        .collect();
    assert_eq!(in_grid, ["a", "b", "c", "d", "e"]);
    // A sort of the view goes first; the manual order only breaks its ties.
    let (_, b) = q(
        &ada,
        "board",
        json!({"group_by": stage, "sorts": [{"column": name, "dir": "desc"}]}),
    )
    .await;
    assert_eq!(cards(&b, doing), ["e", "c", "a"]);

    // Moving a card to another column sets the option; to the first column empties it.
    let (s, _) = api_send(
        &app,
        &ada,
        Method::PATCH,
        &format!("/api/tables/{t}/rows/{}", ids[0]),
        json!({stage.to_string(): done}),
    )
    .await;
    assert_eq!(s, 200);
    let (s, _) = api_send(
        &app,
        &ada,
        Method::PATCH,
        &format!("/api/tables/{t}/rows/{}", ids[1]),
        json!({stage.to_string(): null}),
    )
    .await;
    assert_eq!(s, 200);
    let (_, b) = q(&ada, "board", json!({"group_by": stage})).await;
    assert_eq!(cards(&b, done), ["a"]);
    assert!(cards(&b, todo).is_empty());

    // Reordering needs write on the row: a reader is refused and nothing moves; what
    // cannot be seen does not exist; a position must be a number.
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
    let before = position(&b, "e");
    assert_eq!(reorder(&bob, &ids[4], -5.0).await, 403);
    let (_, b) = q(&bob, "board", json!({"group_by": stage})).await;
    assert_eq!(position(&b, "e"), before);
    assert_eq!(reorder(&ada, &Uuid::new_v4().to_string(), 1.0).await, 404);
    let r = ada
        .post(app.url(&format!("/ui/nodes/{}/reorder", ids[4])))
        .form(&[("position", "first")])
        .send()
        .await
        .unwrap();
    assert!(r.status().is_client_error());

    // A relation with several targets does not group a board and is no chart axis.
    for (renderer, config) in [
        ("board", json!({"group_by": watchers})),
        ("chart", json!({"chart": {"type": "bar", "x": watchers}})),
        (
            "chart",
            json!({"chart": {"type": "bar", "x": name, "series": watchers}}),
        ),
    ] {
        let (s, body) = q(&ada, renderer, config.clone()).await;
        assert_eq!(s, 422, "{config}: {body}");
    }

    // A chart by the select column: its labels in the options' order, each with the
    // option's colour; rows without an option last, without a colour.
    let (s, c) = q(&ada, "chart", json!({"chart": {"type": "bar", "x": stage}})).await;
    assert_eq!(s, 200, "{c}");
    assert_eq!(c["labels"], json!(["Doing", "Done", "(empty)"]));
    assert_eq!(c["colors"], json!(["amber", "green", null]));
    assert_eq!(c["series"][0]["data"], json!([2.0, 1.0, 2.0]));
    // As the series: one series per option, in that order and colour.
    let (_, c) = q(
        &ada,
        "chart",
        json!({"chart": {"type": "bar", "x": name, "series": stage}}),
    )
    .await;
    let series: Vec<_> = c["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| (s["name"].as_str().unwrap().to_string(), s["color"].clone()))
        .collect();
    assert_eq!(
        series,
        vec![
            ("Doing".to_string(), json!("amber")),
            ("Done".to_string(), json!("green")),
            ("(empty)".to_string(), json!(null)),
        ]
    );
    // After the options are put in another order, so are the labels.
    let (s, _) = api_send(
        &app,
        &ada,
        Method::POST,
        &format!("/api/columns/{stage}/choices/order"),
        json!({"order": [done, doing, todo]}),
    )
    .await;
    assert_eq!(s, 204);
    let (_, c) = q(&ada, "chart", json!({"chart": {"type": "pie", "x": stage}})).await;
    assert_eq!(c["labels"], json!(["Done", "Doing", "(empty)"]));
    assert_eq!(c["colors"], json!(["green", "amber", null]));
    app.stop().await;
}
