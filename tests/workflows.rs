//! Workflows: saving, the refusal to remove a state in use, and defaults and overrides
//! that affect only objects created afterwards. Only the master edits workflows; a space
//! is overridden by its administrators.

mod common;

use common::*;
use reqwest::Method;
use serde_json::{Value, json};
use uuid::Uuid;

/// (workflow name, state name) of an object.
async fn state_of(app: &TestApp, id: Uuid) -> Option<(String, String)> {
    let mut owner = app.owner().await;
    sqlx::query_as(
        "select w.name, s.name from object o
         join workflow w on w.id = o.workflow_id
         join workflow_state s on s.workflow_id = o.workflow_id and s.id = o.state_id
         where o.id = $1",
    )
    .bind(id)
    .fetch_optional(&mut owner)
    .await
    .unwrap()
}

fn in_state(w: &str, s: &str) -> Option<(String, String)> {
    Some((w.to_string(), s.to_string()))
}

async fn facet(app: &TestApp, name: &str) -> i32 {
    app.as_master::<i32>("select id from facet_def where name = $1", &[name])
        .await
}

async fn save(app: &TestApp, c: &reqwest::Client, def: Value) -> (u16, Value) {
    let (s, v) = api_send(app, c, Method::POST, "/ui/admin/workflows", def).await;
    (s.as_u16(), v)
}

async fn assign(
    app: &TestApp,
    c: &reqwest::Client,
    path: &str,
    facet: i32,
    workflow: Option<i64>,
) -> u16 {
    c.post(app.url(path))
        .form(&[
            ("facet", facet.to_string()),
            (
                "workflow",
                workflow.map(|w| w.to_string()).unwrap_or_default(),
            ),
        ])
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

async fn move_to(app: &TestApp, c: &reqwest::Client, id: Uuid, state: &str) -> u16 {
    c.post(app.url(&format!("/ui/nodes/{id}/state")))
        .form(&[("state", state)])
        .send()
        .await
        .unwrap()
        .status()
        .as_u16()
}

fn review() -> Value {
    json!({
        "name": "Sign-off",
        "states": [
            {"name": "Written", "category": "open", "initial": true},
            {"name": "Being \"checked\"", "category": "active"},
            {"name": "Signed", "category": "done"},
        ],
        "transitions": [
            {"from": "Written", "to": "Being \"checked\"", "right": 4},
            {"from": "Being \"checked\"", "to": "Written", "right": 4},
            {"from": "Being \"checked\"", "to": "Signed", "right": 8},
        ],
    })
}

#[tokio::test]
async fn a_workflow_is_saved_and_a_state_in_use_cannot_be_removed() {
    let app = TestApp::start().await;
    app.set_master_password().await;
    let master = app.master().await;
    app.create_user("ada", "ada-password-1").await;
    app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let home = home(&app).await;
    let document = facet(&app, "document").await;

    // Only the master reaches the pages and the actions.
    for path in [
        "/admin/workflows",
        "/admin/workflows/new",
        "/admin/workflows/1",
    ] {
        assert_eq!(get_text(&app, &ada, path).await.0, 404, "{path}");
    }
    assert_eq!(save(&app, &ada, review()).await.0, 404);
    assert_eq!(
        assign(&app, &ada, "/ui/admin/workflows/default", document, None).await,
        404
    );
    assert_eq!(
        app.as_master::<i64>("select count(*) from workflow", &[])
            .await,
        2
    );

    // The list shows the seeded workflows and where they are used.
    let (s, page) = get_text(&app, &master, "/admin/workflows").await;
    assert_eq!(s, 200);
    assert!(page.contains("document review") && page.contains("2 workflows"));
    assert!(
        page.contains("<span class=\"chip\">Documents</span>")
            && page.contains("<span class=\"chip\">Tickets</span>")
    );

    // What is not a workflow is refused, with the reason.
    for (def, why) in [
        (
            json!({"name": " ", "states": [{"name": "a", "category": "open", "initial": true}]}),
            "needs a name",
        ),
        (json!({"name": "x", "states": []}), "at least one state"),
        (
            json!({"name": "x", "states": [{"name": "a", "category": "open"}]}),
            "exactly one state must be the initial",
        ),
        (
            json!({"name": "x", "states": [{"name": "a", "category": "open", "initial": true}, {"name": "b", "category": "done", "initial": true}]}),
            "exactly one",
        ),
        (
            json!({"name": "x", "states": [{"name": "a", "category": "open", "initial": true}, {"name": " a", "category": "done"}]}),
            "must be different",
        ),
        (
            json!({"name": "x", "states": [{"name": "", "category": "open", "initial": true}]}),
            "every state needs a name",
        ),
        (
            json!({"name": "x", "states": [{"name": "a", "category": "open", "initial": true}], "transitions": [{"from": "a", "to": "nowhere"}]}),
            "two different, known states",
        ),
        (
            json!({"name": "x", "states": [{"name": "a", "category": "open", "initial": true}, {"name": "b", "category": "done"}], "transitions": [{"from": "a", "to": "b", "right": 3}]}),
            "read, comment, write or admin",
        ),
        (
            json!({"id": 9999, "name": "x", "states": [{"name": "a", "category": "open", "initial": true}]}),
            "no such workflow",
        ),
    ] {
        let (s, v) = save(&app, &master, def.clone()).await;
        assert_eq!(s, 422, "{def}");
        assert!(
            v.to_string().to_lowercase().contains(why),
            "{v} should say: {why}"
        );
    }
    let (s, _) = save(
        &app,
        &master,
        json!({"name": "x", "states": [{"name": "a", "category": "sideways", "initial": true}]}),
    )
    .await;
    assert!(
        (400..500).contains(&s),
        "an unknown category is refused: {s}"
    );
    assert_eq!(save(&app, &master, json!([1, 2])).await.0, 400);
    assert_eq!(
        app.as_master::<i64>("select count(*) from workflow", &[])
            .await,
        2,
        "nothing half-saved"
    );

    // A new workflow, shown in the editor as it was saved.
    let (s, v) = save(&app, &master, review()).await;
    assert_eq!(s, 200, "{v}");
    let id = v["id"].as_i64().unwrap();
    let (s, page) = get_text(&app, &master, &format!("/admin/workflows/{id}")).await;
    assert_eq!(s, 200);
    assert!(page.contains("data-workflow-editor") && page.contains("Sign-off"));
    assert!(
        page.contains("Being \\&quot;checked\\&quot;"),
        "the definition travels as JSON in an attribute"
    );
    assert_eq!(
        get_text(&app, &master, "/admin/workflows/9999").await.0,
        404
    );
    assert_eq!(
        save(&app, &master, review()).await.0,
        409,
        "names are unique"
    );

    // It becomes the default for documents: only for those created from now on.
    let before = create_node(&app, &ada, home, "document").await;
    assert_eq!(
        assign(
            &app,
            &master,
            "/ui/admin/workflows/default",
            document,
            Some(id)
        )
        .await,
        200
    );
    let after = create_node(&app, &ada, home, "document").await;
    assert_eq!(
        state_of(&app, before).await,
        in_state("document review", "draft")
    );
    assert_eq!(state_of(&app, after).await, in_state("Sign-off", "Written"));
    let (_, page) = get_text(&app, &master, "/admin/workflows").await;
    let row = &page[page.find(&format!("data-workflow=\"{id}\"")).unwrap()..];
    assert!(row[..row.find("</tr>").unwrap()].contains("<span class=\"chip\">Documents</span>"));

    // Transitions and their rights are obeyed, with a name that needs escaping.
    let (_, widget) = get_text(&app, &ada, &format!("/ui/nodes/{after}/state")).await;
    assert!(
        widget.contains("Being &quot;checked&quot;") && !widget.contains("Signed"),
        "{widget}"
    );
    assert_ne!(
        move_to(&app, &ada, after, "Signed").await,
        200,
        "no such transition"
    );
    assert_eq!(move_to(&app, &bob, after, "Being \"checked\"").await, 200);
    assert_eq!(
        state_of(&app, after).await,
        in_state("Sign-off", "Being \"checked\"")
    );
    assert_ne!(
        move_to(&app, &bob, after, "Signed").await,
        200,
        "signing needs admin"
    );
    let (_, widget) = get_text(&app, &bob, &format!("/ui/nodes/{after}/state")).await;
    assert!(!widget.contains("Signed"));
    assert_eq!(move_to(&app, &master, after, "Signed").await, 200);

    // Editing: a state is renamed and one added, the transitions are replaced; objects keep
    // their state through the rename.
    let states: Vec<(i32, String)> = {
        let mut owner = app.owner().await;
        sqlx::query_as(
            "select id, name from workflow_state where workflow_id = $1 order by position",
        )
        .bind(id as i32)
        .fetch_all(&mut owner)
        .await
        .unwrap()
    };
    let sid = |n: &str| states.iter().find(|s| s.1 == n).unwrap().0;
    let edited = json!({
        "id": id, "name": "Sign-off 2",
        "states": [
            {"id": sid("Written"), "name": "Written", "category": "open", "initial": true},
            {"name": "Rejected", "category": "done"},
            {"id": sid("Being \"checked\""), "name": "Checking", "category": "active"},
            {"id": sid("Signed"), "name": "Approved", "category": "done"},
        ],
        "transitions": [{"from": "Written", "to": "Checking"}, {"from": "Checking", "to": "Rejected", "right": 2}],
    });
    let (s, v) = save(&app, &master, edited).await;
    assert_eq!((s, v["id"].as_i64()), (200, Some(id)), "{v}");
    assert_eq!(
        state_of(&app, after).await,
        in_state("Sign-off 2", "Approved")
    );
    let order = app.as_master::<String>("select string_agg(name, ',' order by position) from workflow_state where workflow_id = $1::int", &[&id.to_string()]).await;
    assert_eq!(order, "Written,Rejected,Checking,Approved");
    assert_eq!(
        app.as_master::<i64>(
            "select count(*) from workflow_transition where workflow_id = $1::int",
            &[&id.to_string()]
        )
        .await,
        2
    );

    // A state that objects are in cannot be removed; the answer says how many hold it.
    let third = create_node(&app, &ada, home, "document").await;
    assert_eq!(
        state_of(&app, third).await,
        in_state("Sign-off 2", "Written")
    );
    let without = json!({
        "id": id, "name": "Sign-off 2",
        "states": [
            {"id": sid("Being \"checked\""), "name": "Checking", "category": "active", "initial": true},
            {"id": sid("Signed"), "name": "Approved", "category": "done"},
        ],
    });
    let (s, v) = save(&app, &master, without.clone()).await;
    assert_eq!(s, 422);
    assert!(
        v.to_string().contains("Written") && v.to_string().contains("in use by 1 object"),
        "{v}"
    );
    assert_eq!(
        app.as_master::<i64>(
            "select count(*) from workflow_state where workflow_id = $1::int",
            &[&id.to_string()]
        )
        .await,
        4,
        "nothing changed"
    );
    // The editor is told the count beforehand.
    let (_, page) = get_text(&app, &master, &format!("/admin/workflows/{id}")).await;
    assert!(page.contains("&quot;name&quot;:&quot;Written&quot;,&quot;category&quot;:&quot;open&quot;,&quot;initial&quot;:true,&quot;in_use&quot;:1"), "{page}");
    // "Rejected" holds nothing and goes; once the document has moved on, "Written" goes too.
    assert_eq!(move_to(&app, &ada, third, "Checking").await, 200);
    let (s, v) = save(&app, &master, without).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(
        state_of(&app, third).await,
        in_state("Sign-off 2", "Checking")
    );

    // No default: new documents have no state.
    assert_eq!(
        assign(&app, &master, "/ui/admin/workflows/default", document, None).await,
        200
    );
    let plain = create_node(&app, &ada, home, "document").await;
    assert_eq!(state_of(&app, plain).await, None);
    assert_eq!(
        state_of(&app, third).await,
        in_state("Sign-off 2", "Checking"),
        "existing ones keep theirs"
    );
    assert_eq!(
        assign(
            &app,
            &master,
            "/ui/admin/workflows/default",
            facet(&app, "channel").await,
            Some(id)
        )
        .await,
        422
    );
    app.stop().await;
}

#[tokio::test]
async fn defaults_of_tables_and_overrides_of_spaces_apply_to_new_objects_only() {
    let app = TestApp::start().await;
    app.set_master_password().await;
    let master = app.master().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    app.create_user("bob", "bob-password-1").await;
    let ada = app.login("ada", "ada-password-1").await;
    let bob = app.login("bob", "bob-password-1").await;
    let home = home(&app).await;
    let (document, ticket) = (facet(&app, "document").await, facet(&app, "ticket").await);
    let (_, v) = save(&app, &master, review()).await;
    let flow = v["id"].as_i64().unwrap();

    // A table gets a default: rows created from now on have a state, shown on their page
    // and offered as a column.
    let table = create_node(&app, &ada, home, "datatable").await;
    rename(&app, &ada, table, "Contracts").await;
    let rows = format!("/api/tables/{table}/rows");
    let (_, schema) = api_get(&app, &ada, &format!("/api/tables/{table}/schema")).await;
    assert_eq!(schema["states"], json!([]));
    let name = schema["columns"][0]["id"].as_i64().unwrap().to_string();
    let (_, old) = api_send(&app, &ada, Method::POST, &rows, json!({&name: "Old"})).await;
    let old: Uuid = old["id"].as_str().unwrap().parse().unwrap();
    let (_, page) = get_text(&app, &master, "/admin/workflows").await;
    assert!(page.contains("data-default-for=\"Contracts\""));
    let table_facet = app
        .as_master::<i32>(
            "select id from facet_def where owner_object = $1::uuid",
            &[&table.to_string()],
        )
        .await;
    assert_eq!(
        assign(
            &app,
            &master,
            "/ui/admin/workflows/default",
            table_facet,
            Some(flow)
        )
        .await,
        200
    );
    let (_, new) = api_send(&app, &ada, Method::POST, &rows, json!({&name: "New"})).await;
    let new: Uuid = new["id"].as_str().unwrap().parse().unwrap();
    assert_eq!(state_of(&app, old).await, None);
    assert_eq!(state_of(&app, new).await, in_state("Sign-off", "Written"));
    let (_, schema) = api_get(&app, &ada, &format!("/api/tables/{table}/schema")).await;
    assert_eq!(schema["states"].as_array().unwrap().len(), 3);
    let (_, page) = get_text(&app, &ada, &format!("/t/{table}/r/{new}")).await;
    assert!(page.contains("data-state-of") && page.contains("Written"));
    let (_, page) = get_text(&app, &ada, &format!("/t/{table}/r/{old}")).await;
    assert!(!page.contains("data-state-of"));
    assert_eq!(move_to(&app, &ada, new, "Being \"checked\"").await, 200);
    let (_, page) = get_text(&app, &master, "/admin/workflows").await;
    assert!(page.contains("<span class=\"chip\">Contracts</span>"));

    // A space overrides the default for what is created in it and below it.
    let space = create_node(&app, &ada, home, "space").await;
    rename(&app, &ada, space, "Legal").await;
    let inner = create_node(&app, &ada, space, "space").await;
    let path = format!("/ui/space-workflows/{space}");
    let (s, dialog) = get_text(&app, &ada, &path).await;
    assert_eq!(s, 200);
    assert!(
        dialog.contains("Workflows in “Legal”")
            && dialog.contains("Inherit (document review)")
            && dialog.contains("Inherit (ticket)")
    );
    assert!(dialog.contains("created from then on"));
    assert!(
        !dialog.contains("Contracts"),
        "tables outside the space are not listed"
    );
    let early = create_node(&app, &ada, space, "document").await;
    assert_eq!(assign(&app, &ada, &path, document, Some(flow)).await, 200);
    assert_eq!(assign(&app, &ada, &path, ticket, Some(flow)).await, 200);
    let late = create_node(&app, &ada, space, "document").await;
    let deep = create_node(&app, &ada, inner, "document").await;
    let outside = create_node(&app, &ada, home, "document").await;
    assert_eq!(
        state_of(&app, early).await,
        in_state("document review", "draft")
    );
    assert_eq!(state_of(&app, late).await, in_state("Sign-off", "Written"));
    assert_eq!(state_of(&app, deep).await, in_state("Sign-off", "Written"));
    assert_eq!(
        state_of(&app, outside).await,
        in_state("document review", "draft")
    );
    let r = ada
        .post(app.url("/ui/tickets"))
        .form(&[
            ("container", space.to_string()),
            ("title", "A contract".to_string()),
        ])
        .send()
        .await
        .unwrap();
    let t: Uuid = r.json::<Value>().await.unwrap()["id"]
        .as_str()
        .unwrap()
        .parse()
        .unwrap();
    assert_eq!(state_of(&app, t).await, in_state("Sign-off", "Written"));
    // The inner space says what it inherits, and may override again.
    let (_, dialog) = get_text(&app, &ada, &format!("/ui/space-workflows/{inner}")).await;
    assert!(dialog.contains("Inherit (Sign-off)"));
    let (_, page) = get_text(&app, &master, "/admin/workflows").await;
    assert!(page.contains("Documents in Legal") && page.contains("Tickets in Legal"));

    // Removing the override: the default applies again, to new objects.
    assert_eq!(assign(&app, &ada, &path, document, None).await, 200);
    let again = create_node(&app, &ada, space, "document").await;
    assert_eq!(
        state_of(&app, again).await,
        in_state("document review", "draft")
    );
    assert_eq!(state_of(&app, late).await, in_state("Sign-off", "Written"));

    // Only administrators of the space; only spaces; only kinds that take a workflow.
    assert_eq!(get_text(&app, &bob, &path).await.0, 403);
    assert_eq!(assign(&app, &bob, &path, document, Some(flow)).await, 403);
    assert_eq!(
        get_text(&app, &ada, &format!("/ui/space-workflows/{late}"))
            .await
            .0,
        404
    );
    assert_eq!(
        assign(&app, &ada, &path, facet(&app, "channel").await, Some(flow)).await,
        422
    );
    app.restrict(ada_id, space).await;
    assert_eq!(get_text(&app, &bob, &path).await.0, 404);
    let (_, menu) = get_text(&app, &ada, &format!("/s/{space}")).await;
    assert!(menu.contains("Workflows in this space"));
    app.stop().await;
}
