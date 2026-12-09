//! Workflows: their states and transitions, where each is used, the default per kind of
//! object and the overrides of a space. Everything is changed through the SQL functions,
//! which check who may: the master for workflows and system defaults, the administrators
//! of a table or a space for theirs.

use crate::db::AppResult;
use crate::model::policy;
use serde::Serialize;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

#[derive(Debug, Clone, Serialize)]
pub struct State {
    pub id: i32,
    pub name: String,
    pub category: String,
    pub initial: bool,
    /// How many objects are in this state (live or in the trash), as far as the caller
    /// can see them; the database counts all of them when a state is to be removed.
    pub in_use: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Transition {
    pub from: i32,
    pub to: i32,
    pub right: i32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Workflow {
    pub id: i32,
    pub name: String,
    pub states: Vec<State>,
    pub transitions: Vec<Transition>,
    /// Where it applies to new objects: "Documents", "Tickets in Support", ...
    pub used_by: Vec<String>,
}

/// Every workflow, by name.
pub async fn list(conn: &mut PgConnection) -> AppResult<Vec<Workflow>> {
    let flows: Vec<(i32, String)> =
        sqlx::query_as("select id, name from workflow order by lower(name), id")
            .fetch_all(&mut *conn)
            .await?;
    let states: Vec<(i32, i32, String, String, bool, i64)> = sqlx::query_as(
        "select s.workflow_id, s.id, s.name, s.category, s.is_initial,
                (select count(*) from object o
                 where o.workflow_id = s.workflow_id and o.state_id = s.id)
         from workflow_state s
         order by s.workflow_id, s.position, s.id",
    )
    .fetch_all(&mut *conn)
    .await?;
    let transitions: Vec<(i32, i32, i32, i32)> = sqlx::query_as(
        "select workflow_id, from_state, to_state, required_right from workflow_transition
         order by workflow_id, from_state, to_state",
    )
    .fetch_all(&mut *conn)
    .await?;
    let kinds = kinds(conn).await?;
    // Where a workflow is used: in spaces that can be navigated to (section 1.3).
    let spaces = super::nodes::navigable_spaces(conn).await?;
    let overrides: Vec<(i32, String, String)> = sqlx::query_as(
        "select cw.workflow_id, f.name, coalesce(n.title, '')
         from container_workflow cw
         join facet_def f on f.id = cw.facet_id
         join node n on n.id = cw.container_id
         where n.deleted_at is null and (n.facet <> 'space' or n.id = any($1))
         order by n.title",
    )
    .bind(spaces)
    .fetch_all(&mut *conn)
    .await?;
    let table_names: Vec<(String, String)> = kinds
        .iter()
        .map(|k| (k.facet_name.clone(), k.label.clone()))
        .collect();
    Ok(flows
        .into_iter()
        .map(|(id, name)| {
            let mut used_by: Vec<String> = kinds
                .iter()
                .filter(|k| k.workflow == Some(id))
                .map(|k| k.label.clone())
                .collect();
            for (wf, facet, space) in &overrides {
                if *wf == id {
                    let what = table_names
                        .iter()
                        .find(|t| &t.0 == facet)
                        .map(|t| t.1.as_str())
                        .unwrap_or("Objects");
                    let space = if space.trim().is_empty() {
                        "Untitled"
                    } else {
                        space
                    };
                    used_by.push(format!("{what} in {space}"));
                }
            }
            Workflow {
                id,
                name,
                states: states
                    .iter()
                    .filter(|s| s.0 == id)
                    .map(|s| State {
                        id: s.1,
                        name: s.2.clone(),
                        category: s.3.clone(),
                        initial: s.4,
                        in_use: s.5,
                    })
                    .collect(),
                transitions: transitions
                    .iter()
                    .filter(|t| t.0 == id)
                    .map(|t| Transition {
                        from: t.1,
                        to: t.2,
                        right: t.3,
                    })
                    .collect(),
                used_by,
            }
        })
        .collect())
}

pub async fn get(conn: &mut PgConnection, id: i32) -> AppResult<Option<Workflow>> {
    Ok(list(conn).await?.into_iter().find(|w| w.id == id))
}

/// Saves a workflow definition `{id?, name, states: [{id?, name, category, initial}],
/// transitions: [{from, to, right}]}` (transitions name their states); returns its id.
pub async fn save(conn: &mut PgConnection, def: &Value) -> AppResult<i32> {
    // The same checks as in the database, made first so that the refusal needs no
    // statement. Only the master gets this far in the interface; the database still asks.
    let id = def.get("id").and_then(Value::as_i64);
    let stored: Vec<(i32, String, i64)> = sqlx::query_as(
        "select s.id, s.name, (select count(*) from object o
                               where o.workflow_id = s.workflow_id and o.state_id = s.id)
         from workflow_state s where s.workflow_id = $1 order by s.position, s.id",
    )
    .bind(id.and_then(|i| i32::try_from(i).ok()))
    .fetch_all(&mut *conn)
    .await?;
    let stored: Vec<policy::StoredState> = stored
        .into_iter()
        .map(|(id, name, in_use)| policy::StoredState { id, name, in_use })
        .collect();
    policy::check_definition(def, &stored)
        .map_err(|m| crate::db::AppError::Rule(crate::db::presentable(&m)))?;
    Ok(sqlx::query_scalar("select workflow_save($1)")
        .bind(def)
        .fetch_one(conn)
        .await?)
}

/// A kind of object that can have a workflow: documents, tickets, or the rows of a table.
#[derive(Debug, Clone)]
pub struct Kind {
    pub facet: i32,
    pub facet_name: String,
    /// "Documents", "Tickets", or the table's title.
    pub label: String,
    /// The table, for rows.
    pub table: Option<Uuid>,
    /// The default workflow.
    pub workflow: Option<i32>,
}

/// The kinds that take a workflow, as far as the caller can see them: documents and
/// tickets first, then the tables by title.
pub async fn kinds(conn: &mut PgConnection) -> AppResult<Vec<Kind>> {
    type Row = (i32, String, bool, Option<Uuid>, Option<String>, Option<i32>);
    let rows: Vec<Row> = sqlx::query_as(
        "select f.id, f.name, f.is_system, f.owner_object, n.title, f.workflow_id
         from facet_def f
         left join node n on n.id = f.owner_object and n.deleted_at is null
         where (f.is_system and f.name in ('document', 'ticket'))
            or (not f.is_system and n.id is not null)
         order by f.is_system desc, (f.name = 'ticket'), lower(coalesce(n.title, '')), f.id",
    )
    .fetch_all(conn)
    .await?;
    Ok(rows
        .into_iter()
        .map(|(facet, name, system, table, title, workflow)| Kind {
            facet,
            label: match (system, name.as_str()) {
                (true, "document") => "Documents".into(),
                (true, _) => "Tickets".into(),
                _ => match title.as_deref().map(str::trim) {
                    Some(t) if !t.is_empty() => t.to_string(),
                    _ => "Untitled".into(),
                },
            },
            facet_name: name,
            table,
            workflow,
        })
        .collect())
}

/// Sets or removes the default workflow of a kind.
pub async fn set_default(
    conn: &mut PgConnection,
    facet: i32,
    workflow: Option<i32>,
) -> AppResult<()> {
    sqlx::query("select facet_set_workflow($1, $2)")
        .bind(facet)
        .bind(workflow)
        .execute(conn)
        .await?;
    Ok(())
}

/// What a space overrides: for each kind that can be created in it, the override (if any).
#[derive(Debug, Clone)]
pub struct Override {
    pub kind: Kind,
    /// The workflow set on this very space.
    pub own: Option<i32>,
    /// What applies without it: an override further up, or the default.
    pub inherited: Option<i32>,
}

/// The overrides of a space: documents, tickets, and the tables inside the space.
pub async fn overrides(conn: &mut PgConnection, space: Uuid) -> AppResult<Vec<Override>> {
    let inside: Vec<Uuid> = sqlx::query_scalar(
        "with recursive down as (
           select id from object where id = $1
           union all
           select o.id from object o join down d on o.container_id = d.id
           where o.deleted_at is null)
         select t.object_id from datatable t join down d on d.id = t.object_id",
    )
    .bind(space)
    .fetch_all(&mut *conn)
    .await?;
    let own: Vec<(i32, i32)> = sqlx::query_as(
        "select facet_id, workflow_id from container_workflow where container_id = $1",
    )
    .bind(space)
    .fetch_all(&mut *conn)
    .await?;
    let parent: Option<Uuid> = sqlx::query_scalar("select container_id from object where id = $1")
        .bind(space)
        .fetch_optional(&mut *conn)
        .await?
        .flatten();
    let mut out = Vec::new();
    for kind in kinds(conn).await? {
        if kind.table.is_some_and(|t| !inside.contains(&t)) {
            continue;
        }
        let inherited: Option<i32> = match parent {
            Some(p) => {
                sqlx::query_scalar("select workflow_for($1, $2)")
                    .bind(kind.facet)
                    .bind(p)
                    .fetch_one(&mut *conn)
                    .await?
            }
            None => kind.workflow,
        };
        out.push(Override {
            own: own.iter().find(|o| o.0 == kind.facet).map(|o| o.1),
            inherited,
            kind,
        });
    }
    Ok(out)
}

/// Sets or removes the override of a space for one kind.
pub async fn set_override(
    conn: &mut PgConnection,
    space: Uuid,
    facet: i32,
    workflow: Option<i32>,
) -> AppResult<()> {
    sqlx::query("select container_workflow_set($1, $2, $3)")
        .bind(space)
        .bind(facet)
        .bind(workflow)
        .execute(conn)
        .await?;
    Ok(())
}
