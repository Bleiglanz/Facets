//! Search: the text of documents, tickets and messages (full-text indexes), ticket
//! numbers, and the titles of spaces, documents, tables, channels, tickets and files;
//! quick-open results and recently changed objects. Row level security decides what is
//! found.

use crate::db::AppResult;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

/// Marks a match in snippets; never appears in user text we render.
pub const MARK_START: &str = "\u{2}";
pub const MARK_END: &str = "\u{3}";

/// The type filter: the facet to search (empty for everything) and its label.
pub const TYPES: [(&str, &str); 8] = [
    ("", "All"),
    ("document", "Documents"),
    ("ticket", "Tickets"),
    ("message", "Messages"),
    ("channel", "Channels"),
    ("file", "Files"),
    ("datatable", "Tables"),
    ("space", "Spaces"),
];

/// The filter value if it is a known one, else "everything".
pub fn kind_of(t: &str) -> &'static str {
    TYPES.iter().map(|t| t.0).find(|k| *k == t).unwrap_or("")
}

#[derive(sqlx::FromRow, Debug, Clone)]
pub struct Hit {
    pub id: Uuid,
    pub facet: String,
    /// The title; for a message, the page it was posted on.
    pub title: String,
    pub snippet: Option<String>,
    /// Where it is; for a message, who wrote it.
    pub container_title: Option<String>,
    pub changed_at: Option<OffsetDateTime>,
    /// Exact title 3, title contains the query 2, else the text rank.
    #[sqlx(default)]
    pub score: f32,
}

fn like(q: &str) -> String {
    format!(
        "%{}%",
        q.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}

/// "T-12", "t-12" or "12": a ticket number.
fn ticket_number(q: &str) -> Option<i64> {
    let digits = q
        .strip_prefix("T-")
        .or_else(|| q.strip_prefix("t-"))
        .unwrap_or(q);
    if digits.is_empty() || digits.len() > 12 || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    digits.parse().ok()
}

/// What matches the query, best first: titles, then text. `kind` narrows it to one type
/// (see [`TYPES`]).
pub async fn search(
    conn: &mut PgConnection,
    q: &str,
    kind: &str,
    limit: i64,
) -> AppResult<Vec<Hit>> {
    let q = q.trim();
    if q.is_empty() {
        return Ok(Vec::new());
    }
    // A space among the results is one that can be navigated to (section 1.3).
    let spaces = super::nodes::navigable_spaces(conn).await?;
    let mut hits: Vec<Hit> = if kind == "message" {
        Vec::new()
    } else {
        sqlx::query_as(
            "with query as (select websearch_to_tsquery('simple', $1) as tsq),
             fts as (
               select d.object_id as id,
                      ts_rank(to_tsvector('simple', d.title || ' ' || d.body), tsq) as rank,
                      ts_headline('simple', d.body, tsq,
                                  'StartSel=' || chr(2) || ', StopSel=' || chr(3) ||
                                  ', MaxWords=24, MinWords=8, MaxFragments=1') as snippet
               from document d join object o on o.id = d.object_id, query
               where o.deleted_at is null
                 and to_tsvector('simple', d.title || ' ' || d.body) @@ tsq
               union all
               select k.object_id,
                      ts_rank(to_tsvector('simple', k.title || ' ' || k.description), tsq),
                      ts_headline('simple', k.description, tsq,
                                  'StartSel=' || chr(2) || ', StopSel=' || chr(3) ||
                                  ', MaxWords=24, MinWords=8, MaxFragments=1')
               from ticket k join object o on o.id = k.object_id, query
               where o.deleted_at is null
                 and to_tsvector('simple', k.title || ' ' || k.description) @@ tsq
               union all
               select k.object_id, 3.0::real, null::text
               from ticket k join object o on o.id = k.object_id
               where o.deleted_at is null and k.number = $5
             ),
             titles as (
               select n.id, 0.0::real as rank, null::text as snippet
               from node n
               left join channel c on c.object_id = n.id
               where n.deleted_at is null
                 and n.facet in ('space', 'document', 'datatable', 'channel', 'ticket', 'file')
                 and n.title ilike $2
                 and coalesce(c.is_direct, false) = false
                 and (n.facet <> 'space' or n.id = any($7))
             ),
             hits as (
               select id, max(rank) as rank, max(snippet) as snippet
               from (select * from fts union all select * from titles) h
               group by id
             )
             select n.id, n.facet,
                    case when k.number is not null then 'T-' || k.number || ' ' || coalesce(n.title, '')
                         else coalesce(n.title, '') end as title,
                    case when h.snippet is not null and position(chr(2) in h.snippet) > 0
                         then h.snippet end as snippet,
                    c.title as container_title,
                    (select max(ts) from op where op.object_id = n.id) as changed_at,
                    (case when lower(n.title) = lower($3) then 3.0
                          when n.title ilike $2 then 2.0 else 0.0 end + h.rank)::real as score
             from hits h
             join node n on n.id = h.id
             left join ticket k on k.object_id = n.id
             left join node c on c.id = n.container_id
             where n.deleted_at is null and ($6 = '' or n.facet = $6)
             order by score desc, lower(n.title)
             limit $4",
        )
        .bind(q)
        .bind(like(q))
        .bind(q)
        .bind(limit)
        .bind(ticket_number(q))
        .bind(kind)
        .bind(&spaces)
        .fetch_all(&mut *conn)
        .await?
    };
    if kind.is_empty() || kind == "message" {
        hits.extend(messages(conn, q, limit).await?);
        // Titles first, then text by rank; the sort is stable, so equal scores keep their order.
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits.truncate(limit as usize);
    }
    Ok(hits)
}

/// Messages whose text matches, with the page they were posted on.
async fn messages(conn: &mut PgConnection, q: &str, limit: i64) -> AppResult<Vec<Hit>> {
    type Row = (
        Uuid,
        Option<String>,
        Option<String>,
        OffsetDateTime,
        f32,
        Uuid,
        bool,
    );
    let rows: Vec<Row> = sqlx::query_as(
        "with query as (select websearch_to_tsquery('simple', $1) as tsq)
         select m.object_id,
                ts_headline('simple', m.body, tsq,
                            'StartSel=' || chr(2) || ', StopSel=' || chr(3) ||
                            ', MaxWords=24, MinWords=8, MaxFragments=1'),
                p.name, o.created_at,
                least(ts_rank(to_tsvector('simple', m.body), tsq), 1.0)::real,
                case when pf.name = 'message' then po.container_id else o.container_id end,
                coalesce(ch.is_direct, false)
         from query, message m
         join object o on o.id = m.object_id
         join object po on po.id = o.container_id
         join facet_def pf on pf.id = po.facet_id
         left join channel ch
           on ch.object_id = case when pf.name = 'message' then po.container_id else o.container_id end
         left join principal p on p.object_id = o.created_by
         where o.deleted_at is null and po.deleted_at is null
           and to_tsvector('simple', m.body) @@ tsq
         order by 5 desc, o.created_at desc
         limit $2",
    )
    .bind(q)
    .bind(limit)
    .fetch_all(&mut *conn)
    .await?;
    let places: Vec<Uuid> = rows.iter().map(|r| r.5).collect();
    let found = super::refs::resolve(conn, &places).await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, snippet, author, at, score, place, direct)| {
            // A message whose page is gone or unreadable is not offered.
            let page = found.get(&place)?;
            Some(Hit {
                id,
                facet: "message".into(),
                title: if direct {
                    "Direct message".into()
                } else {
                    page.title.clone()
                },
                snippet: snippet.filter(|s| s.contains(MARK_START)),
                container_title: author,
                changed_at: Some(at),
                score,
            })
        })
        .collect())
}

/// Recently changed objects the caller can open (empty palette query).
pub async fn recent(conn: &mut PgConnection, limit: i64) -> AppResult<Vec<Hit>> {
    let spaces = super::nodes::navigable_spaces(conn).await?;
    Ok(sqlx::query_as(
        "select n.id, n.facet,
                case when k.number is not null then 'T-' || k.number || ' ' || coalesce(n.title, '')
                     else coalesce(n.title, '') end as title,
                null::text as snippet, c.title as container_title, r.changed_at
         from (select object_id, max(ts) as changed_at from op
               where ts > now() - interval '90 days'
               group by object_id order by max(ts) desc limit 200) r
         join node n on n.id = r.object_id
         left join node c on c.id = n.container_id
         left join ticket k on k.object_id = n.id
         left join channel ch on ch.object_id = n.id
         where n.deleted_at is null
           and n.facet in ('space', 'document', 'datatable', 'channel', 'ticket')
           and coalesce(ch.is_direct, false) = false
           and (n.facet <> 'space' or n.id = any($2))
         order by r.changed_at desc
         limit $1",
    )
    .bind(limit)
    .bind(spaces)
    .fetch_all(conn)
    .await?)
}

#[cfg(test)]
mod tests {
    #[test]
    fn ticket_numbers_are_recognised() {
        assert_eq!(super::ticket_number("T-12"), Some(12));
        assert_eq!(super::ticket_number("t-7"), Some(7));
        assert_eq!(super::ticket_number("42"), Some(42));
        assert_eq!(super::ticket_number("T-"), None);
        assert_eq!(super::ticket_number("T-1x"), None);
        assert_eq!(super::ticket_number("12 monkeys"), None);
        assert_eq!(super::kind_of("ticket"), "ticket");
        assert_eq!(super::kind_of("'; drop"), "");
    }

    #[test]
    fn like_patterns_are_escaped() {
        assert_eq!(super::like("50%_x"), "%50\\%\\_x%");
    }
}
