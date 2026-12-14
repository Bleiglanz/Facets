//! Navigation nodes: spaces, documents and tables (the `node` view), read through RLS.

use super::policy;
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
    /// The place among its siblings (`object.position`), for reordering.
    pub position: f64,
}

/// Siblings in their manual order, then by title.
const SIBLING_ORDER: &str = "n.position, lower(n.title), n.id";

// "Has children" asks for the first child in the order of the index on (container_id,
// id). Without that order PostgreSQL expects an average container (thousands of objects
// once a large table exists), reads the whole of `object` for every sibling to find one,
// and never finds it for a page that has none (found by the load test of part 4: 3 s for
// a space of 250 pages beside a table of 100,000 rows, 20 ms with the order).
const TREE_COLS: &str = "n.id, n.container_id, n.facet, coalesce(n.title, '') as title,
    (n.facet <> 'datatable' and exists (
        select 1 from (
          select c.id from node c where c.container_id = n.id and c.deleted_at is null
            and c.facet in ('space', 'document', 'datatable', 'channel')
          order by c.container_id, c.id limit 1) first_child)) as has_children,
    my_rights(n.id) as rights, n.position";

/// The spaces that can be navigated to and picked from (implementation3.md section 1.3):
/// the one function behind the sidebar tree, the move dialog, the "make a ticket or
/// document" dialog, the embed picker, search and palette results, and the workflow
/// overrides. The database gives the spaces the caller can read; `policy::navigable`
/// decides, the same way for everyone including the master.
pub async fn navigable_spaces(conn: &mut PgConnection) -> AppResult<Vec<Uuid>> {
    let rows: Vec<(Uuid, Option<Uuid>, bool, Option<String>)> = sqlx::query_as(
        "select n.id, n.container_id, n.deleted_at is not null, r.name
         from node n left join core_ref r on r.object_id = n.id
         where n.facet = 'space'
         order by n.created_at, n.id",
    )
    .fetch_all(conn)
    .await?;
    let spaces: Vec<policy::SpaceInfo> = rows
        .into_iter()
        .map(|(id, container, deleted, core_ref)| policy::SpaceInfo {
            id,
            container,
            readable: true,
            deleted,
            core_ref,
        })
        .collect();
    Ok(policy::navigable(&spaces))
}

/// What the listings add to their `where`: a space must be one of the navigable ones
/// (bound as `$n`, a uuid array); other kinds of object pass.
pub fn only_navigable(alias: &str, param: usize) -> String {
    format!("({alias}.facet <> 'space' or {alias}.id = any(${param}))")
}

/// The navigable root spaces, Home first.
pub async fn roots(conn: &mut PgConnection) -> AppResult<Vec<TreeNode>> {
    let spaces = navigable_spaces(conn).await?;
    let sql = format!(
        "select {TREE_COLS} from node n
         where n.container_id is null and n.deleted_at is null and n.facet = 'space'
           and n.id = any($1)
         order by (n.id = (select object_id from core_ref where name = 'home')) desc, {SIBLING_ORDER}"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(spaces)
        .fetch_all(conn)
        .await?)
}

/// Readable objects whose container the caller cannot read: they have no place in the tree
/// below a root, so the sidebar lists them under "Shared with you".
pub async fn orphans(conn: &mut PgConnection) -> AppResult<Vec<TreeNode>> {
    let spaces = navigable_spaces(conn).await?;
    let sql = format!(
        "select {TREE_COLS} from node n
         where n.container_id is not null and n.deleted_at is null
           and n.facet in ('space', 'document', 'datatable', 'channel')
           and not exists (select 1 from object o where o.id = n.container_id)
           and not exists (select 1 from channel d where d.object_id = n.id and d.is_direct)
           and {}
         order by lower(n.title), n.id",
        only_navigable("n", 1)
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(spaces)
        .fetch_all(conn)
        .await?)
}

pub async fn children(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<TreeNode>> {
    let spaces = navigable_spaces(conn).await?;
    let sql = format!(
        "select {TREE_COLS} from node n
         where n.container_id = $1 and n.deleted_at is null
           and n.facet in ('space', 'document', 'datatable', 'channel')
           and {}
         order by {SIBLING_ORDER}",
        only_navigable("n", 2)
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(id)
        .bind(spaces)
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
    /// The tags the caller can read, for the tag line under the title.
    pub tags: sqlx::types::Json<Vec<crate::model::tags::Tag>>,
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
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "select n.id, n.container_id, n.facet, coalesce(n.title, '') as title, n.created_at,
                n.created_by, cp.name as creator, n.deleted_at,
                ws.name as state, ws.category as state_category,
                n.updated_at as changed_at, up.name as changed_by,
                my_rights(n.id) as rights, {tags} as tags
         from node n
         left join workflow_state ws on ws.workflow_id = n.workflow_id and ws.id = n.state_id
         left join principal cp on cp.object_id = n.created_by
         left join principal up on up.object_id = n.updated_by
         where n.id = $1",
        tags = crate::model::rowsql::tags_expr("n.id"),
    )))
    .bind(id)
    .fetch_optional(conn)
    .await?)
}

/// NotFound unless the object exists, is not deleted and the caller can read it. For
/// requests that name an object they are about to hand to a function: the function says
/// "permission denied" for an object the caller cannot see, and an object that cannot be
/// seen must answer like one that does not exist (404). The function still decides about
/// every other right.
pub async fn must_read(conn: &mut PgConnection, id: Uuid) -> AppResult<()> {
    let readable: bool = sqlx::query_scalar(
        "select exists (select 1 from object where id = $1 and deleted_at is null)",
    )
    .bind(id)
    .fetch_one(conn)
    .await?;
    if readable {
        Ok(())
    } else {
        Err(AppError::NotFound)
    }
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

/// The children of a space for its page, with state and last change, in the order of the
/// sidebar.
pub async fn space_children(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<Child>> {
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(format!(
        "select n.id, n.facet, coalesce(n.title, '') as title, ws.name as state,
                ws.category as state_category, n.updated_at as changed_at, up.name as changed_by
         from node n
         left join workflow_state ws on ws.workflow_id = n.workflow_id and ws.id = n.state_id
         left join principal up on up.object_id = n.updated_by
         where n.container_id = $1 and n.deleted_at is null
           and n.facet in ('space', 'document', 'datatable', 'channel')
         order by {SIBLING_ORDER}"
    )))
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

// ---------------------------------------------------------------------------
// Actions. Each first checks that the caller can see the object (RLS), so an unreadable
// object answers 404 like a missing one; the SQL functions then check the rights.
// ---------------------------------------------------------------------------

use crate::db::AppError;

/// The facet name of a visible object ("space", "document", "datatable", "principal",
/// or "row" for rows of user tables), and whether it is deleted.
pub async fn visible_facet(conn: &mut PgConnection, id: Uuid) -> AppResult<(String, bool)> {
    let row: Option<(String, bool, bool)> = sqlx::query_as(
        "select f.name, f.is_system, o.deleted_at is not null
         from object o join facet_def f on f.id = o.facet_id where o.id = $1",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?;
    match row {
        Some((name, true, deleted)) => Ok((name, deleted)),
        Some((_, false, deleted)) => Ok(("row".into(), deleted)),
        None => Err(AppError::NotFound),
    }
}

pub fn clean_title(title: &str) -> AppResult<String> {
    let t = title.trim().replace(['\n', '\r'], " ");
    if t.chars().count() > 500 {
        return Err(AppError::Rule(
            "The title is too long (500 characters at most)".into(),
        ));
    }
    Ok(t)
}

/// Creates a root space (the master only; the database enforces it).
pub async fn create_root_space(conn: &mut PgConnection) -> AppResult<Uuid> {
    Ok(sqlx::query_scalar("select space_create('Untitled')")
        .fetch_one(conn)
        .await?)
}

/// Creates a space, document or table titled "Untitled" inside `container`.
pub async fn create(conn: &mut PgConnection, container: Uuid, facet: &str) -> AppResult<Uuid> {
    let (cf, deleted) = visible_facet(conn, container).await?;
    if deleted {
        return Err(AppError::NotFound);
    }
    if cf != "space" && cf != "document" {
        return Err(AppError::Rule(
            "Pages can only be created inside spaces and documents".into(),
        ));
    }
    if facet == "channel" && cf != "space" {
        return Err(AppError::Rule(
            "Channels can only be created inside spaces".into(),
        ));
    }
    let id: Uuid = match facet {
        "channel" => {
            sqlx::query_scalar("select channel_create($1, 'new-channel')")
                .bind(container)
                .fetch_one(&mut *conn)
                .await?
        }
        "document" => {
            sqlx::query_scalar("select document_create($1, 'Untitled')")
                .bind(container)
                .fetch_one(&mut *conn)
                .await?
        }
        "space" => {
            sqlx::query_scalar("select space_create('Untitled', $1)")
                .bind(container)
                .fetch_one(&mut *conn)
                .await?
        }
        "datatable" => {
            let id: Uuid = sqlx::query_scalar("select datatable_create($1, 'Untitled')")
                .bind(container)
                .fetch_one(&mut *conn)
                .await?;
            // Every table starts with its primary column.
            sqlx::query("select datatable_add_column($1, 'Name', 'text')")
                .bind(id)
                .execute(&mut *conn)
                .await?;
            id
        }
        _ => return Err(AppError::BadRequest("unknown kind".into())),
    };
    Ok(id)
}

/// Renames a space, document or table.
pub async fn rename(conn: &mut PgConnection, id: Uuid, title: &str) -> AppResult<()> {
    let title = clean_title(title)?;
    let (facet, deleted) = visible_facet(conn, id).await?;
    if deleted {
        return Err(AppError::NotFound);
    }
    let sql = match facet.as_str() {
        "space" => "update space set name = $2 where object_id = $1",
        "document" => "update document set title = $2 where object_id = $1",
        "channel" => "update channel set name = $2 where object_id = $1 and not is_direct",
        "datatable" => {
            sqlx::query("select datatable_rename($1, $2)")
                .bind(id)
                .bind(&title)
                .execute(&mut *conn)
                .await?;
            return Ok(());
        }
        _ => {
            return Err(AppError::BadRequest(
                "this object cannot be renamed here".into(),
            ));
        }
    };
    let n = sqlx::query(sql)
        .bind(id)
        .bind(&title)
        .execute(&mut *conn)
        .await?
        .rows_affected();
    if n == 0 {
        // Visible but not updatable: RLS refused the write.
        return Err(AppError::Forbidden);
    }
    Ok(())
}

pub async fn move_to(conn: &mut PgConnection, id: Uuid, container: Uuid) -> AppResult<()> {
    let (facet, deleted) = visible_facet(conn, id).await?;
    if deleted || facet == "principal" {
        return Err(AppError::NotFound);
    }
    let (cf, cdeleted) = visible_facet(conn, container).await?;
    if cdeleted {
        return Err(AppError::NotFound);
    }
    if cf != "space" && cf != "document" {
        return Err(AppError::Rule(
            "Pages can only be moved into spaces and documents".into(),
        ));
    }
    if facet == "row" {
        return Err(AppError::Rule("Rows stay in their table".into()));
    }
    sqlx::query("select object_move($1, $2)")
        .bind(id)
        .bind(container)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Home and the Directory are referenced by name; they stay where they are.
async fn is_core(conn: &mut PgConnection, id: Uuid) -> AppResult<bool> {
    Ok(
        sqlx::query_scalar("select exists (select 1 from core_ref where object_id = $1)")
            .bind(id)
            .fetch_one(conn)
            .await?,
    )
}

pub async fn delete(conn: &mut PgConnection, id: Uuid) -> AppResult<()> {
    let (facet, deleted) = visible_facet(conn, id).await?;
    if deleted || facet == "principal" {
        return Err(AppError::NotFound);
    }
    if is_core(conn, id).await? {
        return Err(AppError::Rule(
            "This space belongs to the workspace and cannot be deleted".into(),
        ));
    }
    sqlx::query("select object_delete($1)")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub async fn restore(conn: &mut PgConnection, id: Uuid) -> AppResult<()> {
    let (facet, deleted) = visible_facet(conn, id).await?;
    if !deleted || facet == "principal" {
        return Err(AppError::NotFound);
    }
    sqlx::query("select object_restore($1)")
        .bind(id)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

/// Puts an object at `position` among its siblings: between two of them, the mean of their
/// positions. The database checks the write right.
pub async fn reorder(conn: &mut PgConnection, id: Uuid, position: f64) -> AppResult<()> {
    if !position.is_finite() {
        return Err(AppError::BadRequest("not a position".into()));
    }
    let (facet, deleted) = visible_facet(conn, id).await?;
    if deleted || facet == "principal" || facet == "message" {
        return Err(AppError::NotFound);
    }
    sqlx::query("select object_reorder($1, $2)")
        .bind(id)
        .bind(position)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

pub async fn set_state(conn: &mut PgConnection, id: Uuid, state: &str) -> AppResult<()> {
    let (_, deleted) = visible_facet(conn, id).await?;
    if deleted {
        return Err(AppError::NotFound);
    }
    sqlx::query("select object_set_state($1, $2)")
        .bind(id)
        .bind(state)
        .execute(&mut *conn)
        .await?;
    Ok(())
}

#[derive(sqlx::FromRow, Clone, Debug)]
pub struct Transition {
    pub name: String,
    pub category: String,
}

/// The states the caller may move the object to from its current state.
pub async fn transitions(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<Transition>> {
    Ok(sqlx::query_as(
        "select ws.name, ws.category
         from object o
         join workflow_transition t on t.workflow_id = o.workflow_id and t.from_state = o.state_id
         join workflow_state ws on ws.workflow_id = t.workflow_id and ws.id = t.to_state
         where o.id = $1 and my_rights(o.id) & t.required_right <> 0
         order by ws.position, ws.id",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

/// A container for the move dialog's tree picker.
#[derive(sqlx::FromRow, Clone, Debug)]
pub struct Place {
    pub id: Uuid,
    pub container_id: Option<Uuid>,
    pub facet: String,
    pub title: String,
    pub writable: bool,
}

/// Every navigable space and every readable, live document: the possible move targets.
pub async fn places(conn: &mut PgConnection) -> AppResult<Vec<Place>> {
    let spaces = navigable_spaces(conn).await?;
    let sql = format!(
        "select n.id, n.container_id, n.facet, coalesce(n.title, '') as title,
                my_rights(n.id) & 4 <> 0 as writable
         from node n
         where n.deleted_at is null and n.facet in ('space', 'document')
           and {}
           and not in_templates(n.id)
         order by {SIBLING_ORDER}",
        only_navigable("n", 1)
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(spaces)
        .fetch_all(conn)
        .await?)
}

#[derive(sqlx::FromRow, Clone, Debug)]
pub struct TrashItem {
    pub id: Uuid,
    pub facet: String,
    pub table_id: Option<Uuid>,
    pub title: Option<String>,
    pub deleted_at: OffsetDateTime,
    pub deleted_by: Option<String>,
    pub container_title: Option<String>,
}

/// Deleted objects the caller may restore: only the roots of each deletion. Title, who
/// deleted and when come from the master row, for rows of user tables too.
pub async fn trash(conn: &mut PgConnection) -> AppResult<Vec<TrashItem>> {
    Ok(sqlx::query_as(
        "select o.id,
                case when f.is_system then f.name else 'row' end as facet,
                case when f.is_system then null else f.owner_object end as table_id,
                case when k.number is not null then 'T-' || k.number || ' ' || o.title
                     else o.title end as title,
                o.deleted_at,
                dp.name as deleted_by,
                cn.title as container_title
         from object o
         join facet_def f on f.id = o.facet_id
         left join node cn on cn.id = o.container_id
         left join ticket k on k.object_id = o.id
         left join principal dp on dp.object_id = o.deleted_by
         where o.deleted_at is not null
           and f.name not in ('principal', 'message')
           and not exists (select 1 from object c
                           where c.id = o.container_id and c.deleted_at = o.deleted_at)
           and my_rights(o.id) & 4 <> 0
         order by o.deleted_at desc
         limit 500",
    )
    .fetch_all(conn)
    .await?)
}
