//! Navigation nodes: spaces, documents and tables (the `node` view), read through RLS.

use crate::db::AppResult;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(sqlx::FromRow, Clone, Debug)]
pub struct TreeNode {
    pub id: Uuid,
    pub container_id: Option<Uuid>,
    pub facet: String,
    pub title: String,
    pub has_children: bool,
    pub rights: i32,
}

const TREE_COLS: &str = "n.id, n.container_id, n.facet, coalesce(n.title, '') as title,
    (n.facet <> 'datatable' and exists (
        select 1 from node c where c.container_id = n.id and c.deleted_at is null
          and c.facet in ('space', 'document', 'datatable'))) as has_children,
    my_rights(n.id) as rights";

/// Root spaces except the Directory.
pub async fn roots(conn: &mut PgConnection) -> AppResult<Vec<TreeNode>> {
    let sql = format!(
        "select {TREE_COLS} from node n
         where n.container_id is null and n.deleted_at is null and n.facet = 'space'
           and n.id is distinct from (select object_id from core_ref where name = 'directory')
         order by (n.id = (select object_id from core_ref where name = 'home')) desc, n.created_at, n.id"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .fetch_all(conn)
        .await?)
}

/// Readable objects whose container the caller cannot read: they have no place in the tree
/// below a root, so the sidebar lists them under "Shared with you".
pub async fn orphans(conn: &mut PgConnection) -> AppResult<Vec<TreeNode>> {
    let sql = format!(
        "select {TREE_COLS} from node n
         where n.container_id is not null and n.deleted_at is null
           and n.facet in ('space', 'document', 'datatable')
           and not exists (select 1 from object o where o.id = n.container_id)
         order by n.title, n.id"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .fetch_all(conn)
        .await?)
}

pub async fn children(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<TreeNode>> {
    let sql = format!(
        "select {TREE_COLS} from node n
         where n.container_id = $1 and n.deleted_at is null
           and n.facet in ('space', 'document', 'datatable')
         order by n.created_at, n.id"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .fetch_all(conn)
        .await?)
}

#[derive(sqlx::FromRow, Clone, Debug)]
pub struct Crumb {
    pub id: Uuid,
    pub facet: String,
    pub title: String,
}

/// Breadcrumb from the root down, stopping at the first unreadable ancestor.
pub async fn path(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<Crumb>> {
    Ok(sqlx::query_as(
        "select id, facet, coalesce(title, '') as title from node_path($1) order by depth desc",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

#[derive(sqlx::FromRow, Clone, Debug)]
pub struct Node {
    pub id: Uuid,
    pub container_id: Option<Uuid>,
    pub facet: String,
    pub title: String,
    pub created_at: OffsetDateTime,
    pub created_by: Uuid,
    pub creator: Option<String>,
    pub deleted_at: Option<OffsetDateTime>,
    pub state: Option<String>,
    pub state_category: Option<String>,
    pub changed_at: Option<OffsetDateTime>,
    pub changed_by: Option<String>,
    pub rights: i32,
}

impl Node {
    pub fn can_read(&self) -> bool {
        self.rights & 1 != 0
    }
    pub fn can_write(&self) -> bool {
        self.rights & 4 != 0
    }
    pub fn can_admin(&self) -> bool {
        self.rights & 8 != 0
    }
}

/// A navigation node with what its page shows. None when unknown or unreadable.
pub async fn get(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<Node>> {
    Ok(sqlx::query_as(
        "select n.id, n.container_id, n.facet, coalesce(n.title, '') as title, n.created_at,
                n.created_by, cp.name as creator, n.deleted_at,
                ws.name as state, ws.category as state_category,
                last.ts as changed_at, last.actor_name as changed_by,
                my_rights(n.id) as rights
         from node n
         left join workflow_state ws on ws.workflow_id = n.workflow_id and ws.id = n.state_id
         left join principal cp on cp.object_id = n.created_by
         left join lateral (
             select op.ts, p.name as actor_name from op
             left join principal p on p.object_id = op.actor
             where op.object_id = n.id
             order by op.ts desc, op.seq desc limit 1) last on true
         where n.id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?)
}

/// A live (not deleted) node of the given facet, or None.
pub async fn get_live(conn: &mut PgConnection, id: Uuid, facet: &str) -> AppResult<Option<Node>> {
    Ok(get(conn, id)
        .await?
        .filter(|n| n.deleted_at.is_none() && n.facet == facet))
}

#[derive(sqlx::FromRow, Clone, Debug)]
pub struct Child {
    pub id: Uuid,
    pub facet: String,
    pub title: String,
    pub state: Option<String>,
    pub state_category: Option<String>,
    pub changed_at: Option<OffsetDateTime>,
    pub changed_by: Option<String>,
}

/// The children of a space for its page, with state and last change.
pub async fn space_children(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<Child>> {
    Ok(sqlx::query_as(
        "select n.id, n.facet, coalesce(n.title, '') as title, ws.name as state,
                ws.category as state_category, last.ts as changed_at, last.actor_name as changed_by
         from node n
         left join workflow_state ws on ws.workflow_id = n.workflow_id and ws.id = n.state_id
         left join lateral (
             select op.ts, p.name as actor_name from op
             left join principal p on p.object_id = op.actor
             where op.object_id = n.id
             order by op.ts desc, op.seq desc limit 1) last on true
         where n.container_id = $1 and n.deleted_at is null
           and n.facet in ('space', 'document', 'datatable')
         order by n.created_at, n.id",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

pub async fn home_id(conn: &mut PgConnection) -> AppResult<Option<Uuid>> {
    Ok(
        sqlx::query_scalar("select object_id from core_ref where name = 'home'")
            .fetch_optional(conn)
            .await?,
    )
}

pub async fn my_rights(conn: &mut PgConnection, id: Uuid) -> AppResult<i32> {
    Ok(sqlx::query_scalar("select my_rights($1)")
        .bind(id)
        .fetch_one(conn)
        .await?)
}
