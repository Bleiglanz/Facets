//! Templates: blueprints of documents, tables and spaces. Using one copies it
//! (`template_use`), saving one copies the original into the template (`template_save`);
//! `object_copy` is also "Duplicate". The built-in templates are JSON blueprints in the
//! binary, installed once through the public SQL functions as the master.

use crate::db::{AppError, AppResult};
use serde::Deserialize;
use serde_json::Value;
use sqlx::{PgConnection, PgPool};
use std::collections::HashMap;
use uuid::Uuid;

#[derive(sqlx::FromRow, Clone, Debug)]
pub struct Template {
    pub id: Uuid,
    pub name: String,
    pub description: String,
    /// "document", "datatable" or "space".
    pub kind: String,
    pub source: Uuid,
    pub builtin: bool,
    pub rights: i32,
    /// Who made it; nobody for the ones that ship with the application.
    pub author: Option<String>,
}

const COLS: &str = "t.object_id as id, t.name, t.description, t.kind, t.source,
    t.builtin is not null as builtin, my_rights(t.object_id) as rights,
    case when t.builtin is null then
      (select p.name from principal p where p.object_id = o.created_by) end as author";

/// Every template the caller can read: the built-in ones first, then by name.
pub async fn list(conn: &mut PgConnection) -> AppResult<Vec<Template>> {
    let sql = format!(
        "select {COLS} from template t join object o on o.id = t.object_id
         where o.deleted_at is null and t.source is not null
         order by (t.builtin is null), lower(t.name), t.object_id"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .fetch_all(conn)
        .await?)
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<Template>> {
    let sql = format!(
        "select {COLS} from template t join object o on o.id = t.object_id
         where t.object_id = $1 and o.deleted_at is null and t.source is not null"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_optional(conn)
        .await?)
}

/// One line of the preview of a blueprint's structure.
#[derive(sqlx::FromRow, Clone, Debug, PartialEq, Eq)]
pub struct OutlineItem {
    pub template: Uuid,
    pub depth: i32,
    /// A facet name, or "column".
    pub kind: String,
    pub title: String,
}

/// How many lines of structure a preview shows per template.
pub const OUTLINE_LIMIT: usize = 12;

/// The structure of the blueprints of the given templates: what lies inside each, to three
/// levels, and the columns of each table. Read through the caller's rights.
pub async fn outlines(
    conn: &mut PgConnection,
    templates: &[Uuid],
) -> AppResult<HashMap<Uuid, Vec<OutlineItem>>> {
    let rows: Vec<OutlineItem> = sqlx::query_as(
        "with recursive sub as (
           select t.object_id as template, n.id, n.facet, coalesce(n.title, '') as title, 0 as depth,
                  array[]::text[] as path
           from template t join node n on n.id = t.source
           where t.object_id = any($1) and n.deleted_at is null
           union all
           select s.template, n.id, n.facet, coalesce(n.title, ''), s.depth + 1,
                  s.path || (to_char(n.position, 'FM0000000000000000.000000') || n.id::text)
           from sub s join node n on n.container_id = s.id
           where n.deleted_at is null and s.depth < 3
             and n.facet in ('space', 'document', 'datatable', 'channel', 'view')
         ),
         lines as (
           select template, depth, facet as kind, title, path, 0 as part, 0 as ord from sub
           union all
           select s.template, s.depth + 1, 'column', c.name, s.path, 1, c.id
           from sub s
           join datatable d on d.object_id = s.id
           join column_def c on c.facet_id = d.row_facet and c.dropped_at is null
         )
         select template, depth, kind, title from lines
         order by template, path, part, ord",
    )
    .bind(templates)
    .fetch_all(conn)
    .await?;
    let mut out: HashMap<Uuid, Vec<OutlineItem>> = HashMap::new();
    for r in rows {
        out.entry(r.template).or_default().push(r);
    }
    Ok(out)
}

/// The name of a template or of a copy: trimmed, at most 200 characters, not empty.
pub fn clean_name(name: &str) -> AppResult<String> {
    let name = name.trim();
    if name.is_empty() {
        return Err(AppError::Rule("Give it a name".into()));
    }
    if name.chars().count() > 200 {
        return Err(AppError::Rule(
            "The name is too long (200 characters at most)".into(),
        ));
    }
    Ok(name.to_string())
}

fn clean_description(text: &str) -> AppResult<String> {
    let text = text.trim();
    if text.chars().count() > 2000 {
        return Err(AppError::Rule(
            "The description is too long (2,000 characters at most)".into(),
        ));
    }
    Ok(text.to_string())
}

/// The title of a duplicate: "Plan" becomes "Plan (copy)".
pub fn copy_title(title: &str) -> String {
    let title = title.trim();
    if title.is_empty() {
        return "Untitled (copy)".into();
    }
    let kept: String = title.chars().take(193).collect();
    format!("{kept} (copy)")
}

/// `template_save`: a copy of `src` becomes the blueprint of a new template.
pub async fn save(
    conn: &mut PgConnection,
    src: Uuid,
    name: &str,
    description: &str,
) -> AppResult<Uuid> {
    let name = clean_name(name)?;
    let description = clean_description(description)?;
    Ok(sqlx::query_scalar("select template_save($1, $2, $3)")
        .bind(src)
        .bind(name)
        .bind(description)
        .fetch_one(conn)
        .await?)
}

/// `template_use`: a copy of the blueprint in `container`. Answers the new object and its
/// facet.
pub async fn use_in(
    conn: &mut PgConnection,
    template: Uuid,
    container: Uuid,
) -> AppResult<(Uuid, String)> {
    let id: Uuid = sqlx::query_scalar("select template_use($1, $2)")
        .bind(template)
        .bind(container)
        .fetch_one(&mut *conn)
        .await?;
    Ok((id, facet_of(conn, id).await?))
}

/// "Duplicate": a copy beside the original, rows included. Answers the copy and its facet.
pub async fn duplicate(conn: &mut PgConnection, src: Uuid) -> AppResult<(Uuid, String)> {
    let found: Option<(Option<Uuid>, Option<String>)> = sqlx::query_as(
        "select n.container_id, n.title from node n where n.id = $1 and n.deleted_at is null",
    )
    .bind(src)
    .fetch_optional(&mut *conn)
    .await?;
    let (container, title) = found.ok_or(AppError::NotFound)?;
    let container =
        container.ok_or_else(|| AppError::Rule("A root space cannot be duplicated".into()))?;
    let id: Uuid = sqlx::query_scalar("select object_copy($1, $2, true, $3)")
        .bind(src)
        .bind(container)
        .bind(copy_title(title.as_deref().unwrap_or("")))
        .fetch_one(&mut *conn)
        .await?;
    Ok((id, facet_of(conn, id).await?))
}

async fn facet_of(conn: &mut PgConnection, id: Uuid) -> AppResult<String> {
    Ok(sqlx::query_scalar("select facet from node where id = $1")
        .bind(id)
        .fetch_one(conn)
        .await?)
}

/// Name and description, by whoever may write the template. Not found otherwise: row
/// level security leaves the row untouched.
pub async fn update(
    conn: &mut PgConnection,
    id: Uuid,
    name: &str,
    description: &str,
) -> AppResult<()> {
    let name = clean_name(name)?;
    let description = clean_description(description)?;
    let done = sqlx::query(
        "update template t set name = $2, description = $3
         where t.object_id = $1
           and exists (select 1 from object o where o.id = t.object_id and o.deleted_at is null)",
    )
    .bind(id)
    .bind(name)
    .bind(description)
    .execute(conn)
    .await?;
    if done.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(())
}

// ---------------------------------------------------------------------------
// The templates that ship with the application
// ---------------------------------------------------------------------------

const BUILTIN: &str = include_str!("../builtin/templates.json");

#[derive(Deserialize, Debug)]
pub struct Blueprint {
    pub key: String,
    pub name: String,
    pub description: String,
    pub root: Item,
}

#[derive(Deserialize, Debug)]
#[serde(tag = "kind", rename_all = "lowercase", deny_unknown_fields)]
pub enum Item {
    Space {
        name: String,
        #[serde(default)]
        children: Vec<Item>,
    },
    Document {
        title: String,
        #[serde(default)]
        body: String,
        #[serde(default)]
        children: Vec<Item>,
    },
    Channel {
        name: String,
    },
    Table {
        name: String,
        /// The name relation columns of later tables refer to.
        r#ref: String,
        columns: Vec<ColumnSpec>,
        #[serde(default)]
        views: Vec<ViewSpec>,
    },
    /// A view of the tickets of the space it lies in.
    View {
        name: String,
        source: String,
        renderer: String,
        #[serde(default)]
        config: Value,
    },
}

impl Item {
    /// The kind of template this item is the blueprint of.
    pub fn template_kind(&self) -> Option<&'static str> {
        match self {
            Item::Space { .. } => Some("space"),
            Item::Document { .. } => Some("document"),
            Item::Table { .. } => Some("datatable"),
            Item::Channel { .. } | Item::View { .. } => None,
        }
    }
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct ColumnSpec {
    pub name: String,
    pub r#type: String,
    #[serde(default)]
    pub target: Option<String>,
    #[serde(default)]
    pub multi: bool,
    /// Label and colour of each option of a choice column.
    #[serde(default)]
    pub options: Vec<(String, String)>,
}

#[derive(Deserialize, Debug)]
#[serde(deny_unknown_fields)]
pub struct ViewSpec {
    pub name: String,
    pub renderer: String,
    #[serde(default)]
    pub config: Value,
}

/// The built-in blueprints. They are part of the binary, so a mistake in them is a bug.
pub fn builtin() -> Vec<Blueprint> {
    serde_json::from_str(BUILTIN).expect("the built-in templates are valid JSON")
}

/// In a view's configuration, "$Name" stands for the column of that name.
pub fn resolve_columns(config: &Value, columns: &HashMap<String, i32>) -> Result<Value, String> {
    Ok(match config {
        Value::String(s) => match s.strip_prefix('$') {
            Some(name) => Value::from(
                *columns
                    .get(name)
                    .ok_or_else(|| format!("no column \"{name}\""))?,
            ),
            None => config.clone(),
        },
        Value::Array(items) => Value::Array(
            items
                .iter()
                .map(|v| resolve_columns(v, columns))
                .collect::<Result<_, _>>()?,
        ),
        Value::Object(m) => Value::Object(
            m.iter()
                .map(|(k, v)| Ok((k.clone(), resolve_columns(v, columns)?)))
                .collect::<Result<_, String>>()?,
        ),
        _ => config.clone(),
    })
}

/// Row facets of the tables made so far, by their `ref`.
type Tables = HashMap<String, i32>;

/// Builds one item inside `container` through the public functions. Answers the new
/// object, when the item is one that a template can be the blueprint of.
fn build<'a>(
    conn: &'a mut PgConnection,
    item: &'a Item,
    container: Uuid,
    tables: &'a mut Tables,
) -> std::pin::Pin<Box<dyn Future<Output = AppResult<Uuid>> + Send + 'a>> {
    Box::pin(async move {
        let bad = |m: String| AppError::Internal(anyhow::anyhow!("built-in template: {m}"));
        match item {
            Item::Space { name, children } => {
                let id: Uuid = sqlx::query_scalar("select space_create($1, $2)")
                    .bind(name)
                    .bind(container)
                    .fetch_one(&mut *conn)
                    .await?;
                for c in children {
                    build(conn, c, id, tables).await?;
                }
                Ok(id)
            }
            Item::Document {
                title,
                body,
                children,
            } => {
                let id: Uuid = sqlx::query_scalar("select document_create($1, $2, $3)")
                    .bind(container)
                    .bind(title)
                    .bind(body)
                    .fetch_one(&mut *conn)
                    .await?;
                for c in children {
                    build(conn, c, id, tables).await?;
                }
                Ok(id)
            }
            Item::Channel { name } => Ok(sqlx::query_scalar("select channel_create($1, $2)")
                .bind(container)
                .bind(name)
                .fetch_one(&mut *conn)
                .await?),
            Item::Table {
                name,
                r#ref,
                columns,
                views,
            } => {
                let id: Uuid = sqlx::query_scalar("select datatable_create($1, $2)")
                    .bind(container)
                    .bind(name)
                    .fetch_one(&mut *conn)
                    .await?;
                let facet: i32 =
                    sqlx::query_scalar("select row_facet from datatable where object_id = $1")
                        .bind(id)
                        .fetch_one(&mut *conn)
                        .await?;
                tables.insert(r#ref.clone(), facet);
                let mut ids: HashMap<String, i32> = HashMap::new();
                for col in columns {
                    let target = match &col.target {
                        Some(t) => Some(
                            *tables
                                .get(t)
                                .ok_or_else(|| bad(format!("no table \"{t}\" before {name}")))?,
                        ),
                        None => None,
                    };
                    let cid: i32 =
                        sqlx::query_scalar("select facet_add_column($1, $2, $3, $4, null, $5)")
                            .bind(facet)
                            .bind(&col.name)
                            .bind(&col.r#type)
                            .bind(target)
                            .bind(col.multi)
                            .fetch_one(&mut *conn)
                            .await?;
                    for (label, color) in &col.options {
                        sqlx::query("select choice_add($1, $2, $3)")
                            .bind(cid)
                            .bind(label)
                            .bind(color)
                            .execute(&mut *conn)
                            .await?;
                    }
                    ids.insert(col.name.clone(), cid);
                }
                for v in views {
                    let config = resolve_columns(&v.config, &ids).map_err(bad)?;
                    sqlx::query("select view_create($1, $2, $1, $3, $4, $5)")
                        .bind(id)
                        .bind(&v.name)
                        .bind(facet)
                        .bind(&v.renderer)
                        .bind(config)
                        .execute(&mut *conn)
                        .await?;
                }
                Ok(id)
            }
            Item::View {
                name,
                source,
                renderer,
                config,
            } => {
                if source != "tickets" {
                    return Err(bad(format!("a view of \"{source}\"")));
                }
                // "$Name" stands for a column of the tickets.
                let ids: HashMap<String, i32> = sqlx::query_as(
                    "select name, id from column_def
                     where facet_id = facet('ticket') and dropped_at is null",
                )
                .fetch_all(&mut *conn)
                .await?
                .into_iter()
                .collect();
                let config = resolve_columns(config, &ids).map_err(bad)?;
                Ok(
                    sqlx::query_scalar("select view_create($1, $2, $1, facet('ticket'), $3, $4)")
                        .bind(container)
                        .bind(name)
                        .bind(renderer)
                        .bind(config)
                        .fetch_one(&mut *conn)
                        .await?,
                )
            }
        }
    })
}

/// Installs the built-in templates that are not there yet, each in a transaction of its
/// own, as the master. Answers how many were installed. Safe to run at every start and by
/// several processes at once: the key of a built-in template is unique, so a second
/// installer fails on that one and leaves it to the first.
pub async fn install_builtin(pool: &PgPool) -> AppResult<usize> {
    let mut installed = 0;
    for b in builtin() {
        let kind = b.root.template_kind().ok_or_else(|| {
            AppError::Internal(anyhow::anyhow!("built-in template {}: no blueprint", b.key))
        })?;
        let mut tx = crate::db::begin_as(pool, crate::auth::SYSTEM).await?;
        let there: bool =
            sqlx::query_scalar("select exists (select 1 from template where builtin = $1)")
                .bind(&b.key)
                .fetch_one(&mut *tx)
                .await?;
        if there {
            tx.rollback().await?;
            continue;
        }
        let result: AppResult<()> = async {
            let template: Uuid = sqlx::query_scalar("select template_create($1, $2, $3, $4)")
                .bind(kind)
                .bind(&b.name)
                .bind(&b.description)
                .bind(&b.key)
                .fetch_one(&mut *tx)
                .await?;
            let root = build(&mut tx, &b.root, template, &mut Tables::new()).await?;
            sqlx::query("select template_attach($1, $2)")
                .bind(template)
                .bind(root)
                .execute(&mut *tx)
                .await?;
            Ok(())
        }
        .await;
        crate::db::finish(tx, result).await?;
        installed += 1;
    }
    Ok(installed)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_built_in_templates_are_the_five_of_the_specification() {
        let all = builtin();
        let keys: Vec<&str> = all.iter().map(|b| b.key.as_str()).collect();
        assert_eq!(
            keys,
            [
                "project",
                "crm",
                "meeting-notes",
                "decision-record",
                "inventory"
            ]
        );
        let kinds: Vec<_> = all.iter().map(|b| b.root.template_kind()).collect();
        assert_eq!(
            kinds,
            [
                Some("space"),
                Some("space"),
                Some("document"),
                Some("document"),
                Some("datatable")
            ]
        );
        for b in &all {
            assert!(!b.name.is_empty() && !b.description.is_empty());
            assert!(clean_name(&b.name).is_ok());
        }
    }

    #[test]
    fn the_project_has_a_channel_a_ticket_board_and_a_home_page() {
        let all = builtin();
        let Item::Space { children, .. } = &all[0].root else {
            panic!("the project is a space")
        };
        assert!(children.iter().any(|c| matches!(c, Item::Channel { .. })));
        assert!(children.iter().any(
            |c| matches!(c, Item::View { source, renderer, .. } if source == "tickets" && renderer == "board")
        ));
        assert!(children.iter().any(|c| matches!(c, Item::Document { .. })));
        assert_eq!(Item::Channel { name: "x".into() }.template_kind(), None);
    }

    #[test]
    fn relations_of_the_built_in_tables_name_tables_that_come_before_them() {
        fn walk(item: &Item, seen: &mut Vec<String>) {
            match item {
                Item::Space { children, .. } | Item::Document { children, .. } => {
                    children.iter().for_each(|c| walk(c, seen))
                }
                Item::Table {
                    r#ref,
                    columns,
                    views,
                    ..
                } => {
                    let mut ids = HashMap::new();
                    for (i, c) in columns.iter().enumerate() {
                        assert_eq!(c.r#type == "relation", c.target.is_some(), "{}", c.name);
                        assert_eq!(c.r#type == "choice", !c.options.is_empty(), "{}", c.name);
                        if let Some(t) = &c.target {
                            assert!(seen.contains(t), "{t} comes later");
                        }
                        ids.insert(c.name.clone(), i as i32);
                    }
                    assert_eq!(columns[0].r#type, "text", "the first column is the title");
                    for v in views {
                        resolve_columns(&v.config, &ids).unwrap();
                    }
                    seen.push(r#ref.clone());
                }
                _ => {}
            }
        }
        for b in builtin() {
            walk(&b.root, &mut Vec::new());
        }
    }

    #[test]
    fn a_dollar_name_in_a_configuration_becomes_the_column_id() {
        let ids = HashMap::from([("Stage".to_string(), 7), ("Name".to_string(), 3)]);
        let config = json!({"group_by": "$Stage", "columns": ["$Name", "state"],
                            "sorts": [{"column": "$Name", "dir": "asc"}], "n": 1, "b": null});
        assert_eq!(
            resolve_columns(&config, &ids).unwrap(),
            json!({"group_by": 7, "columns": [3, "state"],
                   "sorts": [{"column": 3, "dir": "asc"}], "n": 1, "b": null})
        );
        assert_eq!(
            resolve_columns(&json!({"group_by": "$Nope"}), &ids).unwrap_err(),
            "no column \"Nope\""
        );
        assert!(resolve_columns(&json!(["$Nope"]), &ids).is_err());
    }

    #[test]
    fn names_are_trimmed_and_limited_and_a_copy_says_so() {
        assert_eq!(clean_name("  Plan ").unwrap(), "Plan");
        assert!(clean_name("   ").is_err());
        assert!(clean_name(&"x".repeat(201)).is_err());
        assert!(clean_name(&"x".repeat(200)).is_ok());
        assert!(clean_description(&"x".repeat(2001)).is_err());
        assert_eq!(clean_description(" a ").unwrap(), "a");
        assert_eq!(copy_title("Plan"), "Plan (copy)");
        assert_eq!(copy_title("  "), "Untitled (copy)");
        assert_eq!(copy_title(&"x".repeat(300)).chars().count(), 200);
    }
}
