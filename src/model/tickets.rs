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
    /// The label and the colour of the priority option; none when the ticket has none.
    pub priority: Option<String>,
    pub priority_color: Option<String>,
    pub due: Option<Date>,
    /// The states the caller may move this ticket to.
    pub to: Vec<String>,
    pub space_id: Option<Uuid>,
    pub space: Option<String>,
}

const CARD: &str = "select k.object_id as id, k.number, k.title, ws.name as state, ws.category,
        a.dst as assignee_id, ap.name as assignee, pc.label as priority,
        pc.color as priority_color, k.due,
        coalesce((select array_agg(s2.name order by s2.position, s2.id)
                  from workflow_transition t
                  join workflow_state s2 on s2.workflow_id = t.workflow_id and s2.id = t.to_state
                  where t.workflow_id = o.workflow_id and t.from_state = o.state_id
                    and my_rights(o.id) & t.required_right <> 0), '{}') as \"to\",
        o.container_id as space_id, sp.name as space
     from ticket k
     join object o on o.id = k.object_id
     left join workflow_state ws on ws.workflow_id = o.workflow_id and ws.id = o.state_id
     left join lateral (
        select e.dst from edge e
        where e.src = k.object_id and e.kind = 'relation' and e.src_column = (select id from assignee)
        order by e.position limit 1) a on true
     left join principal ap on ap.object_id = a.dst
     left join column_choice pc on pc.id = k.priority
     left join space sp on sp.object_id = o.container_id";

/// The relation column of the ticket facet that holds the assignee.
const ASSIGNEE: &str = "with assignee as (
        select c.id from column_def c
        where c.facet_id = facet('ticket') and c.role = 'assignee' and c.dropped_at is null)";

/// The live tickets assigned to `me`, across all spaces: those whose assignee column has
/// an edge to the caller.
pub async fn mine(conn: &mut PgConnection, me: Uuid) -> AppResult<Vec<Card>> {
    let sql = format!(
        "{ASSIGNEE} {CARD}
         where k.object_id in (select e.src from edge e
                               where e.dst = $1 and e.kind = 'relation'
                                 and e.src_column = (select id from assignee))
           and o.deleted_at is null
         order by k.due nulls last, k.number"
    );
    Ok(sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(me)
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
    pub updated_at: OffsetDateTime,
    pub editor: Option<String>,
    pub rights: i32,
}

/// A live ticket the caller can read.
pub async fn head(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<Head>> {
    Ok(sqlx::query_as(
        "select k.object_id as id, o.container_id as space, k.number, ws.name as state,
                ws.category, o.created_at, cp.name as creator, o.updated_at, up.name as editor,
                my_rights(o.id) as rights
         from ticket k
         join object o on o.id = k.object_id
         left join workflow_state ws on ws.workflow_id = o.workflow_id and ws.id = o.state_id
         left join principal cp on cp.object_id = o.created_by
         left join principal up on up.object_id = o.updated_by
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
