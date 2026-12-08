//! Tickets beyond their cells: the board of a space, "My tickets", and what the ticket
//! page shows next to the catalog-driven properties. The cells themselves are read and
//! written through `tables` with the space as the row source (`tables::tickets_of`).

use crate::db::AppResult;
use sqlx::PgConnection;
use time::{Date, OffsetDateTime};
use uuid::Uuid;

/// A ticket as a card of a board or an entry of a list.
#[derive(sqlx::FromRow, Debug, Clone)]
pub struct Card {
    pub id: Uuid,
    pub number: i64,
    pub title: String,
    pub state: Option<String>,
    pub category: Option<String>,
    pub assignee_id: Option<Uuid>,
    pub assignee: Option<String>,
    pub priority: String,
    pub due: Option<Date>,
    /// The states the caller may move this ticket to.
    pub to: Vec<String>,
    pub space_id: Option<Uuid>,
    pub space: Option<String>,
}

const CARD: &str = "select k.object_id as id, k.number, k.title, ws.name as state, ws.category,
        k.assignee as assignee_id, ap.name as assignee, k.priority, k.due,
        coalesce((select array_agg(s2.name order by s2.position, s2.id)
                  from workflow_transition t
                  join workflow_state s2 on s2.workflow_id = t.workflow_id and s2.id = t.to_state
                  where t.workflow_id = o.workflow_id and t.from_state = o.state_id
                    and my_rights(o.id) & t.required_right <> 0), '{}') as \"to\",
        o.container_id as space_id, sp.name as space
     from ticket k
     join object o on o.id = k.object_id
     left join workflow_state ws on ws.workflow_id = o.workflow_id and ws.id = o.state_id
     left join principal ap on ap.object_id = k.assignee
     left join space sp on sp.object_id = o.container_id";

/// The live tickets of a space, oldest first.
pub async fn cards(conn: &mut PgConnection, space: Uuid) -> AppResult<Vec<Card>> {
    let sql =
        format!("{CARD} where o.container_id = $1 and o.deleted_at is null order by k.number");
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(space)
        .fetch_all(conn)
        .await?)
}

/// The live tickets assigned to `me`, across all spaces.
pub async fn mine(conn: &mut PgConnection, me: Uuid) -> AppResult<Vec<Card>> {
    let sql = format!(
        "{CARD} where k.assignee = $1 and o.deleted_at is null
         order by k.due nulls last, k.number"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(me)
        .fetch_all(conn)
        .await?)
}

#[derive(sqlx::FromRow, Debug, Clone)]
pub struct StateCol {
    pub name: String,
    pub category: String,
}

/// The columns of a space's board: the states of the workflow that applies to tickets
/// there, in workflow order.
pub async fn board_states(conn: &mut PgConnection, space: Uuid) -> AppResult<Vec<StateCol>> {
    Ok(sqlx::query_as(
        "select name, category from workflow_state
         where workflow_id = workflow_for(facet('ticket'), $1)
         order by position, id",
    )
    .bind(space)
    .fetch_all(conn)
    .await?)
}

/// What the ticket page shows beside the cells.
#[derive(sqlx::FromRow, Debug, Clone)]
pub struct Head {
    pub id: Uuid,
    pub space: Uuid,
    pub number: i64,
    pub state: Option<String>,
    pub category: Option<String>,
    pub created_at: OffsetDateTime,
    pub creator: Option<String>,
    pub rights: i32,
}

/// A live ticket the caller can read.
pub async fn head(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<Head>> {
    Ok(sqlx::query_as(
        "select k.object_id as id, o.container_id as space, k.number, ws.name as state,
                ws.category, o.created_at, cp.name as creator, my_rights(o.id) as rights
         from ticket k
         join object o on o.id = k.object_id
         left join workflow_state ws on ws.workflow_id = o.workflow_id and ws.id = o.state_id
         left join principal cp on cp.object_id = o.created_by
         where k.object_id = $1 and o.deleted_at is null and o.container_id is not null",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?)
}

/// How many live tickets a space has.
pub async fn count(conn: &mut PgConnection, space: Uuid) -> AppResult<i64> {
    Ok(sqlx::query_scalar(
        "select count(*) from ticket k join object o on o.id = k.object_id
         where o.container_id = $1 and o.deleted_at is null",
    )
    .bind(space)
    .fetch_one(conn)
    .await?)
}
