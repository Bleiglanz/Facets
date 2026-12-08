//! Search: document text (full-text index) and navigation titles; quick-open results and
//! recently changed objects.

use crate::db::AppResult;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

/// Marks a match in snippets; never appears in user text we render.
pub const MARK_START: &str = "\u{2}";
pub const MARK_END: &str = "\u{3}";

#[derive(sqlx::FromRow, Debug, Clone)]
pub struct Hit {
    pub id: Uuid,
    pub facet: String,
    pub title: String,
    pub snippet: Option<String>,
    pub container_title: Option<String>,
    pub changed_at: Option<OffsetDateTime>,
}

fn like(q: &str) -> String {
    format!(
        "%{}%",
        q.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}

/// Documents whose text matches, then other objects whose title contains the query.
pub async fn search(conn: &mut PgConnection, q: &str, limit: i64) -> AppResult<Vec<Hit>> {
    let q = q.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sqlx::query_as(
        "with fts as (
           select d.object_id as id,
                  ts_rank(to_tsvector('simple', d.title || ' ' || d.body),
                          websearch_to_tsquery('simple', $1)) as rank,
                  ts_headline('simple', d.body, websearch_to_tsquery('simple', $1),
                              'StartSel=' || chr(2) || ', StopSel=' || chr(3) ||
                              ', MaxWords=24, MinWords=8, MaxFragments=1') as snippet
           from document d join object o on o.id = d.object_id
           where o.deleted_at is null
             and to_tsvector('simple', d.title || ' ' || d.body) @@ websearch_to_tsquery('simple', $1)
         ),
         titles as (
           select n.id, 0.0::real as rank, null::text as snippet
           from node n
           where n.deleted_at is null and n.facet in ('space', 'document', 'datatable')
             and n.title ilike $2
             and n.id not in (select object_id from core_ref where name in ('directory', 'direct'))
         ),
         hits as (
           select id, max(rank) as rank, max(snippet) as snippet
           from (select * from fts union all select * from titles) h
           group by id
         )
         select n.id, n.facet, coalesce(n.title, '') as title,
                case when h.snippet is not null and position(chr(2) in h.snippet) > 0
                     then h.snippet end as snippet,
                c.title as container_title,
                (select max(ts) from op where op.object_id = n.id) as changed_at
         from hits h
         join node n on n.id = h.id
         left join node c on c.id = n.container_id
         order by (lower(n.title) = lower($3)) desc, (n.title ilike $2) desc, h.rank desc,
                  lower(n.title)
         limit $4",
    )
    .bind(q)
    .bind(like(q))
    .bind(q)
    .bind(limit)
    .fetch_all(conn)
    .await?)
}

/// Recently changed objects the caller can open (empty palette query).
pub async fn recent(conn: &mut PgConnection, limit: i64) -> AppResult<Vec<Hit>> {
    Ok(sqlx::query_as(
        "select n.id, n.facet, coalesce(n.title, '') as title, null::text as snippet,
                c.title as container_title, r.changed_at
         from (select object_id, max(ts) as changed_at from op
               where ts > now() - interval '90 days'
               group by object_id order by max(ts) desc limit 200) r
         join node n on n.id = r.object_id
         left join node c on c.id = n.container_id
         where n.deleted_at is null and n.facet in ('space', 'document', 'datatable')
           and n.id not in (select object_id from core_ref where name in ('directory', 'direct'))
         order by r.changed_at desc
         limit $1",
    )
    .bind(limit)
    .fetch_all(conn)
    .await?)
}

#[cfg(test)]
mod tests {
    #[test]
    fn like_patterns_are_escaped() {
        assert_eq!(super::like("50%_x"), "%50\\%\\_x%");
    }
}
