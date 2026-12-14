//! Templates and copies: duplicating each kind, what a copy remaps and what it leaves,
//! the independence of a copy, the rights on both ends, the built-in templates and the
//! pages of the gallery.

mod common;

use common::*;
use serde_json::Value;
use uuid::Uuid;

const SYSTEM: Uuid = Uuid::from_u128(0x00000000_0000_7000_8000_000000000001);
/// An id that names nothing.
const UNKNOWN: Uuid = Uuid::from_u128(0x01234567_89ab_7cde_8f01_23456789abcd);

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

/// One value of any type from a statement run as `principal`.
async fn one<T>(app: &TestApp, principal: Uuid, sql: &str, binds: &[Uuid]) -> T
where
    T: for<'r> sqlx::Decode<'r, sqlx::Postgres> + sqlx::Type<sqlx::Postgres> + Send + Unpin,
{
    let mut tx = facets::db::begin_as(&app.pool, principal).await.unwrap();
    let mut q = sqlx::query_scalar(sqlx::AssertSqlSafe(sql.to_string()));
    for b in binds {
        q = q.bind(*b);
    }
    let v: T = q.fetch_one(&mut *tx).await.unwrap();
    tx.rollback().await.unwrap();
    v
}

struct World {
    app: TestApp,
    ada: reqwest::Client,
    bob: reqwest::Client,
    cy: reqwest::Client,
    ada_id: Uuid,
    bob_id: Uuid,
    /// A space: ada administers it, bob writes, cy reads.
    team: Uuid,
    /// A space only bob writes; ada and cy read it.
    other: Uuid,
}

async fn world() -> World {
    let app = TestApp::start().await;
    let ada_id = app.create_user("ada", "ada-password-1").await;
    let bob_id = app.create_user("bob", "bob-password-1").await;
    let cy_id = app.create_user("cy", "cy-password-12").await;
    let home = home(&app).await;
    let team = id_as(&app, SYSTEM, "select space_create('Team', $1)", &[home]).await;
    let other = id_as(&app, SYSTEM, "select space_create('Other', $1)", &[home]).await;
    for (space, grants) in [
        (team, vec![(ada_id, 15), (bob_id, 7), (cy_id, 1)]),
        (other, vec![(ada_id, 1), (bob_id, 7), (cy_id, 1)]),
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
    World {
        ada: app.login("ada", "ada-password-1").await,
        bob: app.login("bob", "bob-password-1").await,
        cy: app.login("cy", "cy-password-12").await,
        app,
        ada_id,
        bob_id,
        team,
        other,
    }
}

/// Posts a form; answers the status and the JSON body (null when there is none).
async fn post(w: &World, c: &reqwest::Client, path: &str, form: &[(&str, String)]) -> (u16, Value) {
    let r = c.post(w.app.url(path)).form(form).send().await.unwrap();
    let status = r.status().as_u16();
    let text = r.text().await.unwrap();
    (
        status,
        serde_json::from_str(&text).unwrap_or(Value::String(text)),
    )
}

fn made(v: &Value) -> Uuid {
    v["id"]
        .as_str()
        .unwrap_or_else(|| panic!("{v}"))
        .parse()
        .unwrap()
}

async fn duplicate(w: &World, c: &reqwest::Client, id: Uuid) -> (u16, Value) {
    post(w, c, &format!("/ui/nodes/{id}/duplicate"), &[]).await
}

async fn use_template(w: &World, c: &reqwest::Client, t: Uuid, container: Uuid) -> (u16, Value) {
    post(
        w,
        c,
        &format!("/ui/templates/{t}/use"),
        &[("container", container.to_string())],
    )
    .await
}

async fn save_template(w: &World, c: &reqwest::Client, src: Uuid, name: &str) -> (u16, Value) {
    post(
        w,
        c,
        &format!("/ui/templates/save/{src}"),
        &[
            ("name", name.to_string()),
            ("description", "For tests".to_string()),
        ],
    )
    .await
}

/// A CRM in the team space: Companies, Contacts with a relation to them and a choice
/// column, one row in each, and a board by stage with a filter on each.
struct Crm {
    companies: Uuid,
    contacts: Uuid,
    acme: Uuid,
    view: Uuid,
}

async fn crm(w: &World, container: Uuid) -> Crm {
    let app = &w.app;
    let companies = id_as(
        app,
        w.ada_id,
        "select datatable_create($1, 'Companies')",
        &[container],
    )
    .await;
    let contacts = id_as(
        app,
        w.ada_id,
        "select datatable_create($1, 'Contacts')",
        &[container],
    )
    .await;
    app.exec_as(
        w.ada_id,
        &[
            ("select datatable_add_column($1, 'Name', 'text')", &[companies]),
            ("select datatable_add_column($1, 'Name', 'text')", &[contacts]),
            ("select datatable_add_column($1, 'Company', 'relation', $2)", &[contacts, companies]),
            ("select datatable_add_column($1, 'Notes', 'richtext')", &[contacts]),
            (
                "select facet_add_column((select row_facet from datatable where object_id = $1), 'Stage', 'choice')",
                &[contacts],
            ),
            (
                "select choice_add(c.id, 'New', 'blue'), choice_add(c.id, 'Won', 'green')
                 from column_def c join datatable d on d.row_facet = c.facet_id
                 where d.object_id = $1 and c.name = 'Stage'",
                &[contacts],
            ),
        ],
    )
    .await;
    let acme = id_as(
        app,
        w.ada_id,
        "select row_create($1, '{\"Name\": \"Acme\"}')",
        &[companies],
    )
    .await;
    id_as(
        app,
        w.ada_id,
        "select row_create($1, jsonb_build_object('Name', 'Ada', 'Company', $2::uuid, 'Stage',
           (select ch.id from column_choice ch join column_def c on c.id = ch.column_id
            join datatable d on d.row_facet = c.facet_id
            where d.object_id = $1 and ch.label = 'Won')))",
        &[contacts, acme],
    )
    .await;
    let view = id_as(
        app,
        w.ada_id,
        "select view_create($1, 'By stage', $1, d.row_facet, 'board', jsonb_build_object(
           'group_by', (select id from column_def where facet_id = d.row_facet and name = 'Stage'),
           'filters', jsonb_build_array(
             jsonb_build_object('column', (select id from column_def where facet_id = d.row_facet and name = 'Stage'),
                                'op', 'is', 'value', (select ch.id from column_choice ch join column_def c on c.id = ch.column_id
                                                      where c.facet_id = d.row_facet and ch.label = 'Won')),
             jsonb_build_object('column', (select id from column_def where facet_id = d.row_facet and name = 'Company'),
                                'op', 'contains_any', 'value', jsonb_build_array($2::uuid)))))
         from datatable d where d.object_id = $1",
        &[contacts, acme],
    )
    .await;
    Crm {
        companies,
        contacts,
        acme,
        view,
    }
}

/// The titles of the live objects directly inside a container, as "facet:title", sorted.
async fn inside(app: &TestApp, who: Uuid, container: Uuid) -> Vec<String> {
    one::<Vec<String>>(
        app,
        who,
        "select coalesce(array_agg(case when f.is_system then f.name else 'row' end || ':' || coalesce(o.title, '')
                                   order by f.is_system desc, f.name, o.title), '{}')
         from object o join facet_def f on f.id = o.facet_id
         where o.container_id = $1 and o.deleted_at is null",
        &[container],
    )
    .await
}

#[tokio::test]
async fn a_document_is_duplicated_with_its_text_and_pages_and_is_independent() {
    let w = world().await;
    let app = &w.app;
    let doc = id_as(
        app,
        w.ada_id,
        "select document_create($1, 'Plan', 'What we do next.')",
        &[w.team],
    )
    .await;
    id_as(
        app,
        w.ada_id,
        "select document_create($1, 'Details', 'Below the plan.')",
        &[doc],
    )
    .await;
    // The document is published; its copy starts as a draft again.
    app.exec_as(
        w.ada_id,
        &[("select object_set_state($1, 'review')", &[doc])],
    )
    .await;

    let (s, v) = duplicate(&w, &w.bob, doc).await;
    assert_eq!(s, 201, "{v}");
    let copy = made(&v);
    assert_eq!(v["url"], Value::String(format!("/d/{copy}")));
    assert_ne!(copy, doc);
    let (s, html) = get_text(app, &w.bob, &format!("/d/{copy}")).await;
    assert_eq!(s, 200);
    assert!(html.contains("Plan (copy)"), "the copy says that it is one");
    assert_eq!(
        one::<String>(
            app,
            w.bob_id,
            "select body from document where object_id = $1",
            &[copy]
        )
        .await,
        "What we do next."
    );
    assert_eq!(inside(app, w.ada_id, copy).await, ["document:Details"]);
    assert_eq!(
        one::<String>(
            app,
            w.ada_id,
            "select s.name from object o join workflow_state s on s.id = o.state_id where o.id = $1",
            &[copy]
        )
        .await,
        "draft"
    );
    // It lies beside the original and belongs to whoever copied it.
    assert!(
        one::<bool>(
            app,
            w.ada_id,
            "select o.container_id = $2 and o.created_by = $3 from object o where o.id = $1",
            &[copy, w.team, w.bob_id]
        )
        .await
    );

    // Independent in both directions.
    app.exec_as(
        w.ada_id,
        &[
            (
                "update document set title = 'Plan B' where object_id = $1",
                &[doc],
            ),
            // The text changes only through its function.
            (
                "select richtext_save($1, (select id from column_def
                                            where facet_id = facet('document') and pg_name = 'body'),
                                      '\\x00'::bytea, 'Changed.')",
                &[doc],
            ),
            ("select object_delete($1)", &[doc]),
        ],
    )
    .await;
    let (s, html) = get_text(app, &w.bob, &format!("/d/{copy}")).await;
    assert_eq!(s, 200);
    assert!(html.contains("Plan (copy)") && !html.contains("Plan B"));
    assert_eq!(inside(app, w.ada_id, copy).await, ["document:Details"]);

    // What cannot be duplicated, and by whom.
    let ticket = id_as(
        app,
        w.ada_id,
        "select ticket_create($1, 'A ticket')",
        &[w.team],
    )
    .await;
    assert_eq!(duplicate(&w, &w.ada, ticket).await.0, 422);
    // The team's space has its own access list, which a copy does not take along: the
    // first answer is the question, the confirmed request makes the copy.
    assert_eq!(duplicate(&w, &w.ada, w.team).await.0, 200);
    let confirmed = format!("/ui/nodes/{}/duplicate?confirm=true", w.team);
    assert_eq!(
        post(&w, &w.ada, &confirmed, &[]).await.0,
        201,
        "a space inside Home"
    );
    let home = home(app).await;
    assert_eq!(duplicate(&w, &w.ada, home).await.0, 422, "a root space");
    assert_eq!(duplicate(&w, &w.ada, UNKNOWN).await.0, 404);
    // A reader may not write beside the original.
    assert_eq!(duplicate(&w, &w.cy, copy).await.0, 403);
    // The menus offer it to those who can write.
    let (dup, save) = (
        format!("/ui/nodes/{copy}/duplicate"),
        format!("/ui/templates/save/{copy}"),
    );
    let (_, html) = get_text(app, &w.bob, &format!("/d/{copy}")).await;
    assert!(html.contains(&dup) && html.contains(&save));
    let (_, html) = get_text(app, &w.cy, &format!("/d/{copy}")).await;
    assert!(!html.contains(&dup) && !html.contains(&save));
}

#[tokio::test]
async fn a_table_is_duplicated_with_columns_options_views_and_rows() {
    let w = world().await;
    let app = &w.app;
    let crm = crm(&w, w.team).await;

    let (s, v) = duplicate(&w, &w.ada, crm.contacts).await;
    assert_eq!(s, 201, "{v}");
    let copy = made(&v);
    assert_eq!(v["url"], Value::String(format!("/t/{copy}")));
    // Columns with ids of their own, in the same order, with the title column.
    let cols: Vec<String> = one(
        app,
        w.ada_id,
        "select array_agg(c.name || ':' || c.kind || ':' || coalesce(c.role, '') order by c.id)
         from column_def c join datatable d on d.row_facet = c.facet_id where d.object_id = $1",
        &[copy],
    )
    .await;
    assert_eq!(
        cols,
        [
            "Name:text:title",
            "Company:relation:",
            "Notes:richtext:",
            "Stage:choice:"
        ]
    );
    assert!(
        one::<bool>(
            app,
            w.ada_id,
            "select not exists (select 1 from column_def a join datatable da on da.row_facet = a.facet_id,
                                column_def b join datatable db on db.row_facet = b.facet_id
                                where da.object_id = $1 and db.object_id = $2 and a.id = b.id)",
            &[copy, crm.contacts]
        )
        .await
    );
    // Copied alone, its relation still leads to the original Companies, and the row keeps
    // its company.
    let (s, p) = api_get(app, &w.ada, &format!("/api/tables/{copy}/rows")).await;
    assert_eq!(s, 200, "{p}");
    let rows = p["data"].as_array().unwrap();
    assert_eq!(rows.len(), 1);
    let text = rows[0].to_string();
    assert!(
        text.contains("Ada") && text.contains(&crm.acme.to_string()),
        "{text}"
    );
    let new_row: Uuid = rows[0]["id"].as_str().unwrap().parse().unwrap();
    // The option of the row is the copied option, not the original one.
    assert!(
        one::<bool>(
            app,
            w.ada_id,
            "select (select count(*) from column_choice ch join column_def c on c.id = ch.column_id
                     join datatable d on d.row_facet = c.facet_id where d.object_id = $1) = 2
                and exists (select 1 from edge e where e.src = $2 and e.kind = 'relation' and e.dst = $3)",
            &[copy, new_row, crm.acme]
        )
        .await
    );
    // The view came along, shows the copy, and its filters name the copy's column and option.
    let view: Uuid = one(
        app,
        w.ada_id,
        "select sv.object_id from saved_view sv join object o on o.id = sv.object_id
         where sv.source = $1 and o.deleted_at is null",
        &[copy],
    )
    .await;
    assert_ne!(view, crm.view);
    let (s, data) = get_text(app, &w.ada, &format!("/api/views/{}/data", crm.view)).await;
    assert_eq!(s, 200, "the original view: {data}");
    let (s, data) = get_text(app, &w.ada, &format!("/api/views/{view}/data")).await;
    assert_eq!(s, 200, "{data}");
    assert!(
        data.to_string().contains("Ada"),
        "the filters still match the copied row: {data}"
    );
    assert!(
        one::<bool>(
            app,
            w.ada_id,
            "select (sv.config ->> 'group_by')::int in
                      (select c.id from column_def c where c.facet_id = sv.source_facet)
                and (sv.config #>> '{filters,0,value}')::int in
                      (select ch.id from column_choice ch join column_def c on c.id = ch.column_id
                       where c.facet_id = sv.source_facet)
                and (sv.config #>> '{filters,1,column}')::int in
                      (select c.id from column_def c where c.facet_id = sv.source_facet)
             from saved_view sv where sv.object_id = $1",
            &[view]
        )
        .await,
        "the configuration names the columns and options of the copy"
    );

    // Independent: a new option, a renamed column and a new row in the original.
    app.exec_as(
        w.ada_id,
        &[
            (
                "select choice_add(c.id, 'Lost', 'red') from column_def c join datatable d on d.row_facet = c.facet_id
                 where d.object_id = $1 and c.name = 'Stage'",
                &[crm.contacts],
            ),
            ("select row_create($1, '{\"Name\": \"Ben\"}')", &[crm.contacts]),
            ("select object_delete($1)", &[crm.view]),
        ],
    )
    .await;
    let (_, p) = api_get(app, &w.ada, &format!("/api/tables/{copy}/rows")).await;
    assert_eq!(p["data"].as_array().unwrap().len(), 1);
    assert_eq!(
        api_get(app, &w.ada, &format!("/api/views/{view}/data"))
            .await
            .0,
        200
    );
    assert!(
        one::<bool>(
            app,
            w.ada_id,
            "select count(*) = 2 from column_choice ch join column_def c on c.id = ch.column_id
             join datatable d on d.row_facet = c.facet_id where d.object_id = $1",
            &[copy]
        )
        .await
    );
}

#[tokio::test]
async fn a_space_is_copied_with_relations_between_its_tables_pointing_to_the_copies() {
    let w = world().await;
    let app = &w.app;
    let space = id_as(app, w.ada_id, "select space_create('Sales', $1)", &[w.team]).await;
    let crm = crm(&w, space).await;
    let wiki = id_as(
        app,
        w.ada_id,
        "select document_create($1, 'Wiki', 'Start here.')",
        &[space],
    )
    .await;
    let private = id_as(
        app,
        w.ada_id,
        "select document_create($1, 'Salaries', 'Private.')",
        &[space],
    )
    .await;
    app.restrict(w.ada_id, private).await;
    let channel = id_as(
        app,
        w.ada_id,
        "select channel_create($1, 'general')",
        &[space],
    )
    .await;
    let r = w
        .ada
        .post(app.url(&format!("/ui/messages/{channel}")))
        .json(
            &serde_json::json!({"content": {"type": "doc", "content": [{"type": "paragraph",
              "content": [{"type": "text", "text": "Hello there"}]}]}}),
        )
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 201);
    id_as(
        app,
        w.ada_id,
        "select ticket_create($1, 'A ticket')",
        &[space],
    )
    .await;
    let board = id_as(
        app,
        w.ada_id,
        "select view_create($1, 'Board', $1, facet('ticket'), 'board', '{\"group_by\": \"state\"}')",
        &[space],
    )
    .await;

    // Bob copies it: everything he can read, which is not the private page.
    let (s, v) = duplicate(&w, &w.bob, space).await;
    assert_eq!(s, 201, "{v}");
    let copy = made(&v);
    assert_eq!(
        inside(app, w.ada_id, copy).await,
        [
            "channel:general",
            "datatable:Companies",
            "datatable:Contacts",
            "document:Wiki",
            "view:Board"
        ],
        "no ticket, no private page"
    );
    let (s, html) = get_text(app, &w.bob, &format!("/s/{copy}")).await;
    assert_eq!(s, 200);
    assert!(html.contains("Sales (copy)"));
    // The channel is empty.
    assert!(
        one::<bool>(
            app,
            w.ada_id,
            "select not exists (select 1 from message m join object o on o.id = m.object_id
                                join object c on c.id = o.container_id where c.container_id = $1)",
            &[copy]
        )
        .await
    );
    // The board of tickets shows the tickets of the copy: none.
    let new_board: Uuid = one(
        app,
        w.ada_id,
        "select sv.object_id from saved_view sv where sv.source = $1",
        &[copy],
    )
    .await;
    assert_ne!(new_board, board);
    let (s, data) = api_get(app, &w.bob, &format!("/api/views/{new_board}/data")).await;
    assert_eq!(s, 200, "{data}");
    assert!(!data.to_string().contains("A ticket"));
    // Contacts of the copy relate to Companies of the copy, and Ada to the copied Acme.
    assert!(
        one::<bool>(
            app,
            w.ada_id,
            "select c.target_facet = (select d2.row_facet from datatable d2 join object o2 on o2.id = d2.object_id
                                      where o2.container_id = $1 and o2.title = 'Companies')
                and c.target_facet <> (select row_facet from datatable where object_id = $2)
             from column_def c join datatable d on d.row_facet = c.facet_id
             join object o on o.id = d.object_id
             where o.container_id = $1 and o.title = 'Contacts' and c.name = 'Company'",
            &[copy, crm.companies]
        )
        .await
    );
    assert!(
        one::<bool>(
            app,
            w.ada_id,
            "select t.title = 'Acme' and t.id <> $2 and tt.container_id = $1
             from edge e
             join object s on s.id = e.src
             join object st on st.id = s.container_id
             join object t on t.id = e.dst
             join object tt on tt.id = t.container_id
             where e.kind = 'relation' and st.container_id = $1 and s.title = 'Ada'",
            &[copy, crm.acme]
        )
        .await,
        "the relation points to the copied row"
    );
    // The relation filter of the copied view names the copied row.
    assert!(
        one::<bool>(
            app,
            w.ada_id,
            "select (sv.config #>> '{filters,1,value,0}')::uuid <> $2
             from saved_view sv join object o on o.id = sv.source
             where o.container_id = $1 and o.title = 'Contacts'",
            &[copy, crm.acme]
        )
        .await
    );
    // Permissions are not copied: the copy has none of its own.
    assert!(
        one::<bool>(
            app,
            w.ada_id,
            "with recursive sub as (
               select $1::uuid as id
               union all
               select c.id from object c join sub on c.container_id = sub.id)
             select not exists (select 1 from object o
                                where o.id in (select id from sub)
                                  and o.acl_id <> (select acl_id from object where id = $1))",
            &[copy]
        )
        .await
    );
    // The original is as it was.
    assert_eq!(inside(app, w.ada_id, space).await.len(), 7);
    let (_, html) = get_text(app, &w.ada, &format!("/d/{wiki}")).await;
    assert!(html.contains("Wiki"));
}

#[tokio::test]
async fn a_table_saved_as_a_template_makes_new_tables_for_those_who_may_write() {
    let w = world().await;
    let app = &w.app;
    let crm = crm(&w, w.team).await;

    // A reader does not save a template; a writer does.
    assert_eq!(
        save_template(&w, &w.cy, crm.contacts, "Contact list")
            .await
            .0,
        403
    );
    let (s, html) = get_text(app, &w.cy, &format!("/ui/templates/save/{}", crm.contacts)).await;
    assert_eq!(s, 403, "{html}");
    assert_eq!(save_template(&w, &w.bob, crm.contacts, "  ").await.0, 422);
    let (s, html) = get_text(app, &w.bob, &format!("/ui/templates/save/{}", crm.contacts)).await;
    assert_eq!(s, 200);
    assert!(html.contains("value=\"Contacts\"") && html.contains("its rows are not"));
    let (s, v) = save_template(&w, &w.bob, crm.contacts, "Contact list").await;
    assert_eq!(s, 201, "{v}");
    let template = made(&v);
    assert_eq!(v["url"], Value::String(format!("/templates/{template}")));

    // Everyone sees it in the gallery, with its structure; the blueprint has no rows.
    let (s, html) = get_text(app, &w.ada, &format!("/ui/templates?container={}", w.team)).await;
    assert_eq!(s, 200);
    assert!(html.contains("Contact list") && html.contains("For tests") && html.contains("by bob"));
    let card = &html[html.find(&format!("data-template=\"{template}\"")).unwrap()..];
    let card = &card[..card[20..]
        .find("data-template=\"")
        .map_or(card.len(), |i| i + 20)];
    for part in ["Name", "Company", "Stage", "By stage", "Use this template"] {
        assert!(card.contains(part), "the card lacks {part}: {card}");
    }
    assert!(!card.contains("Ada"), "rows are not part of a template");
    // Not for a container the caller cannot write, and not for one that is not there.
    assert_eq!(
        get_text(app, &w.cy, &format!("/ui/templates?container={}", w.team))
            .await
            .0,
        403
    );
    assert_eq!(
        get_text(app, &w.cy, &format!("/ui/templates?container={}", UNKNOWN))
            .await
            .0,
        404
    );

    // Two tables from it, each with columns of its own and no rows.
    let (s, v1) = use_template(&w, &w.ada, template, w.team).await;
    assert_eq!(s, 201, "{v1}");
    let (s, v2) = use_template(&w, &w.bob, template, w.other).await;
    assert_eq!(s, 201, "{v2}");
    let (t1, t2) = (made(&v1), made(&v2));
    assert_ne!(t1, t2);
    for (c, t) in [(&w.ada, t1), (&w.bob, t2)] {
        let (s, p) = api_get(app, c, &format!("/api/tables/{t}/rows")).await;
        assert_eq!(s, 200, "{p}");
        assert!(p["data"].as_array().unwrap().is_empty());
        let (s, html) = get_text(app, c, &format!("/t/{t}")).await;
        assert_eq!(s, 200);
        assert!(html.contains("Contacts") && html.contains("By stage"));
    }
    // A row in one of them is not in the other.
    id_as(
        app,
        w.ada_id,
        "select row_create($1, '{\"Name\": \"Cleo\"}')",
        &[t1],
    )
    .await;
    let (_, p) = api_get(app, &w.bob, &format!("/api/tables/{t2}/rows")).await;
    assert!(p["data"].as_array().unwrap().is_empty());
    // Changing the original afterwards does not change the template.
    app.exec_as(
        w.ada_id,
        &[(
            "select datatable_add_column($1, 'Later', 'text')",
            &[crm.contacts],
        )],
    )
    .await;
    let (_, v3) = use_template(&w, &w.bob, template, w.other).await;
    assert_eq!(
        one::<i64>(
            app,
            w.bob_id,
            "select count(*) from column_def c join datatable d on d.row_facet = c.facet_id where d.object_id = $1",
            &[made(&v3)]
        )
        .await,
        4
    );

    // Where the caller only reads, a template is not used; an unknown one is not found.
    assert_eq!(use_template(&w, &w.ada, template, w.other).await.0, 403);
    assert_eq!(use_template(&w, &w.cy, template, w.team).await.0, 403);
    assert_eq!(use_template(&w, &w.ada, UNKNOWN, w.team).await.0, 404);

    // The page of the template: its maker edits it, others read it.
    let (s, html) = get_text(app, &w.bob, &format!("/templates/{template}")).await;
    assert_eq!(s, 200);
    assert!(html.contains("template-form") && html.contains("Delete template"));
    assert!(html.contains("Open the blueprint to edit it"));
    let (s, html) = get_text(app, &w.ada, &format!("/templates/{template}")).await;
    assert_eq!(s, 200);
    assert!(!html.contains("template-form") && !html.contains("Delete template"));
    assert!(html.contains("For tests") && html.contains("data-open-blueprint"));
    let edit = [
        ("name", "People".to_string()),
        ("description", "Who we know".to_string()),
    ];
    assert_eq!(
        post(&w, &w.ada, &format!("/ui/templates/{template}"), &edit)
            .await
            .0,
        404
    );
    assert_eq!(
        post(
            &w,
            &w.bob,
            &format!("/ui/templates/{template}"),
            &[("name", " ".to_string())]
        )
        .await
        .0,
        422
    );
    assert_eq!(
        post(&w, &w.bob, &format!("/ui/templates/{template}"), &edit)
            .await
            .0,
        200
    );
    let (_, html) = get_text(app, &w.cy, "/templates").await;
    assert!(
        html.contains("People") && html.contains("Who we know") && !html.contains("Contact list")
    );
    // The blueprint is an ordinary table that its maker can change and others can read.
    let blueprint: Uuid = one(
        app,
        w.ada_id,
        "select source from template where object_id = $1",
        &[template],
    )
    .await;
    assert_eq!(
        get_text(app, &w.ada, &format!("/t/{blueprint}")).await.0,
        200
    );
    app.exec_as(
        w.bob_id,
        &[(
            "select datatable_add_column($1, 'Phone', 'text')",
            &[blueprint],
        )],
    )
    .await;
    let (_, v4) = use_template(&w, &w.bob, template, w.other).await;
    assert_eq!(
        one::<i64>(
            app,
            w.bob_id,
            "select count(*) from column_def c join datatable d on d.row_facet = c.facet_id where d.object_id = $1",
            &[made(&v4)]
        )
        .await,
        5
    );
    // The blueprint is not a place: not in search, not among the move targets.
    let (_, html) = get_text(app, &w.ada, "/search?q=Contacts").await;
    assert!(
        !html.contains(&blueprint.to_string()),
        "the blueprint is not a search result"
    );
    let doc = id_as(
        app,
        w.ada_id,
        "select document_create($1, 'Plan', '')",
        &[w.team],
    )
    .await;
    let (_, html) = get_text(app, &w.bob, &format!("/ui/move/{doc}")).await;
    assert!(
        !html.contains("Templates"),
        "the templates space is not a move target"
    );

    // Deleting: its maker or the master, nobody else.
    let delete = format!("/ui/nodes/{template}/delete");
    assert_eq!(post(&w, &w.ada, &delete, &[]).await.0, 403);
    let (s, v) = post(&w, &w.bob, &delete, &[]).await;
    assert_eq!(s, 200, "{v}");
    assert_eq!(v["container_url"], Value::String("/templates".into()));
    assert_eq!(
        get_text(app, &w.ada, &format!("/templates/{template}"))
            .await
            .0,
        404
    );
    assert_eq!(use_template(&w, &w.bob, template, w.other).await.0, 404);
    let (_, html) = get_text(app, &w.ada, "/templates").await;
    assert!(!html.contains("People"));
    // What was made from it stays.
    assert_eq!(get_text(app, &w.ada, &format!("/t/{t1}")).await.0, 200);
}

#[tokio::test]
async fn the_five_built_in_templates_install_once_and_make_working_objects() {
    let w = world().await;
    let app = &w.app;
    // They were installed when the application started; a second run adds nothing.
    assert_eq!(
        facets::model::templates::install_builtin(&app.pool)
            .await
            .unwrap(),
        0
    );
    let keys: Vec<String> = one(
        app,
        w.ada_id,
        "select array_agg(t.builtin order by t.builtin) from template t
         join object o on o.id = t.object_id where o.deleted_at is null",
        &[],
    )
    .await;
    assert_eq!(
        keys,
        [
            "crm",
            "decision-record",
            "inventory",
            "meeting-notes",
            "project"
        ]
    );
    let id_of = |key: &'static str| async move {
        let mut tx = facets::db::begin_as(&app.pool, w.ada_id).await.unwrap();
        let id: Uuid = sqlx::query_scalar("select object_id from template where builtin = $1")
            .bind(key)
            .fetch_one(&mut *tx)
            .await
            .unwrap();
        tx.rollback().await.unwrap();
        id
    };

    // The gallery lists them first, as built in, with what they contain.
    let (s, html) = get_text(app, &w.bob, &format!("/ui/templates?container={}", w.team)).await;
    assert_eq!(s, 200);
    for name in [
        "Project",
        "CRM",
        "Meeting notes",
        "Decision record",
        "Inventory",
    ] {
        assert!(
            html.contains(&format!(">{name}</a>")),
            "{name} is not in the gallery"
        );
    }
    assert!(html.contains("Built in") && html.contains("Deals") && html.contains("general"));
    // An ordinary user neither changes nor deletes one.
    let project = id_of("project").await;
    let (_, html) = get_text(app, &w.ada, &format!("/templates/{project}")).await;
    assert!(!html.contains("template-form") && !html.contains("Delete template"));
    assert_eq!(
        post(&w, &w.ada, &format!("/ui/nodes/{project}/delete"), &[])
            .await
            .0,
        403
    );

    // Project: a space with a channel, a home page and a board of its tickets that works.
    let (s, v) = use_template(&w, &w.bob, project, w.team).await;
    assert_eq!(s, 201, "{v}");
    let space = made(&v);
    assert_eq!(v["url"], Value::String(format!("/s/{space}")));
    assert_eq!(
        inside(app, w.bob_id, space).await,
        ["channel:general", "document:Home", "view:By priority"]
    );
    let (s, _) = post(
        &w,
        &w.bob,
        "/ui/tickets",
        &[
            ("container", space.to_string()),
            ("title", "First task".to_string()),
        ],
    )
    .await;
    assert!(s == 200 || s == 201, "{s}");
    let board: Uuid = one(
        app,
        w.bob_id,
        "select object_id from saved_view where source = $1",
        &[space],
    )
    .await;
    let (s, data) = api_get(app, &w.bob, &format!("/api/views/{board}/data")).await;
    assert_eq!(s, 200, "{data}");
    assert!(data.to_string().contains("First task"), "{data}");
    let (s, html) = get_text(app, &w.bob, &format!("/s/{space}?tab=tickets")).await;
    assert_eq!(s, 200);
    assert!(html.contains("By priority"));
    let channel: Uuid = one(
        app,
        w.bob_id,
        "select o.id from object o where o.container_id = $1 and o.facet_id = facet('channel')",
        &[space],
    )
    .await;
    assert_eq!(get_text(app, &w.bob, &format!("/c/{channel}")).await.0, 200);

    // CRM: three tables that refer to each other; a deal takes a company of the copy.
    let (s, v) = use_template(&w, &w.bob, id_of("crm").await, w.team).await;
    assert_eq!(s, 201, "{v}");
    let crm = made(&v);
    assert_eq!(
        inside(app, w.bob_id, crm).await,
        [
            "datatable:Companies",
            "datatable:Contacts",
            "datatable:Deals"
        ]
    );
    let table = |name: &'static str| async move {
        let mut tx = facets::db::begin_as(&app.pool, w.bob_id).await.unwrap();
        let id: Uuid =
            sqlx::query_scalar("select id from object where container_id = $1 and title = $2")
                .bind(crm)
                .bind(name)
                .fetch_one(&mut *tx)
                .await
                .unwrap();
        tx.rollback().await.unwrap();
        id
    };
    let (companies, deals) = (table("Companies").await, table("Deals").await);
    let acme = id_as(
        app,
        w.bob_id,
        "select row_create($1, '{\"Name\": \"Acme\"}')",
        &[companies],
    )
    .await;
    id_as(
        app,
        w.bob_id,
        "select row_create($1, jsonb_build_object('Name', 'Big deal', 'Company', $2::uuid, 'Value', 1200,
           'Stage', (select ch.id from column_choice ch join column_def c on c.id = ch.column_id
                     join datatable d on d.row_facet = c.facet_id
                     where d.object_id = $1 and ch.label = 'Proposal')))",
        &[deals, acme],
    )
    .await;
    let (s, p) = api_get(app, &w.bob, &format!("/api/tables/{deals}/rows")).await;
    assert_eq!(s, 200, "{p}");
    assert!(p.to_string().contains("Big deal") && p.to_string().contains(&acme.to_string()));
    let by_stage: Uuid = one(
        app,
        w.bob_id,
        "select object_id from saved_view where source = $1",
        &[deals],
    )
    .await;
    let (s, data) = api_get(app, &w.bob, &format!("/api/views/{by_stage}/data")).await;
    assert_eq!(s, 200, "{data}");
    let text = data.to_string();
    assert!(
        text.contains("Big deal") && text.contains("Proposal") && text.contains("Lost"),
        "{text}"
    );
    // The blueprint took no row.
    assert!(
        one::<bool>(
            app,
            w.ada_id,
            "select not exists (select 1 from object o where o.title in ('Acme', 'Big deal')
                                and in_templates(o.id))",
            &[]
        )
        .await
    );

    // The two pages and the table.
    for (key, title, text) in [
        ("meeting-notes", "Meeting notes", "Agenda"),
        ("decision-record", "Decision record", "Consequences"),
    ] {
        let (s, v) = use_template(&w, &w.bob, id_of(key).await, w.team).await;
        assert_eq!(s, 201, "{v}");
        let doc = made(&v);
        let (s, html) = get_text(app, &w.bob, &format!("/d/{doc}")).await;
        assert_eq!(s, 200);
        assert!(html.contains(title));
        let body: String = one(
            app,
            w.bob_id,
            "select body from document where object_id = $1",
            &[doc],
        )
        .await;
        assert!(body.contains(text), "{body}");
    }
    let (s, v) = use_template(&w, &w.bob, id_of("inventory").await, w.team).await;
    assert_eq!(s, 201, "{v}");
    let inventory = made(&v);
    id_as(
        app,
        w.bob_id,
        "select row_create($1, '{\"Item\": \"Laptop\", \"Quantity\": 3}')",
        &[inventory],
    )
    .await;
    let (s, p) = api_get(app, &w.bob, &format!("/api/tables/{inventory}/rows")).await;
    assert_eq!(s, 200);
    assert!(p.to_string().contains("Laptop"));

    // Twice from the same template: two of them, side by side.
    let (s, v) = use_template(&w, &w.bob, id_of("inventory").await, w.team).await;
    assert_eq!(s, 201);
    assert_ne!(made(&v), inventory);

    // The templates space is no place: not in the sidebar, and its page is the gallery.
    let (_, html) = get_text(app, &w.bob, "/").await;
    assert!(
        !html.contains(">Templates<"),
        "the templates space is in the navigation"
    );
    let (_, html) = get_text(app, &w.bob, "/search?q=Decision+record").await;
    assert!(
        html.contains("1 result"),
        "the copy is found, the blueprint is not: {html}"
    );
    // The master deletes a built-in one; it is not installed again while it lies in the trash.
    let r = app
        .master()
        .await
        .post(app.url(&format!("/ui/nodes/{project}/delete")))
        .send()
        .await
        .unwrap();
    assert_eq!(r.status(), 200);
    assert_eq!(
        facets::model::templates::install_builtin(&app.pool)
            .await
            .unwrap(),
        0
    );
    let (_, html) = get_text(app, &w.bob, "/templates").await;
    assert!(!html.contains(">Project</a>") && html.contains(">CRM</a>"));
}
