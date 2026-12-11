//! Search: the text of documents, tickets and messages (full text, German and English),
//! ticket numbers, and the titles of spaces, documents, tables, channels, tickets and files
//! (trigrams: parts of words and small typing errors);
//! quick-open results and recently changed objects. Row level security decides what is
//! found.

use super::searchq;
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
    /// See `searchq`: a title match is 1 or more, a text match is below 1.
    #[sqlx(default)]
    pub score: f32,
}

/// The excerpt of a text around what matched, marked with [`MARK_START`] and
/// [`MARK_END`]: in the German reading of the text, and where that marks nothing, in the
/// English one. `{text}` is the column, `$1` the input.
fn headline(text: &str) -> String {
    const OPTIONS: &str = "'StartSel=' || chr(2) || ', StopSel=' || chr(3) || \
                           ', MaxWords=24, MinWords=8, MaxFragments=1'";
    format!(
        "(select case when position(chr(2) in g.h) > 0 then g.h
                      else ts_headline('english', {text}, search_query($1), {OPTIONS}) end
          from (select ts_headline('german', {text}, search_query($1), {OPTIONS}) as h) g)"
    )
}

/// How many candidates of each lookup a search within a tag asks for.
const TAGGED_CANDIDATES: i64 = 1000;

/// The condition "`obj` carries the live tag `tag`" (both are SQL of our own writing).
fn carries(obj: &str, tag: &str) -> String {
    format!(
        "exists (select 1 from edge te join tag tg on tg.object_id = te.dst
                 where te.src = {obj} and te.dst = {tag} and te.kind = 'tag' and tg.live)"
    )
}

/// What matches the input, best first: a ticket of that number, titles (the title itself,
/// its start, a part of it, a word close to it), then text by rank. `kind` narrows it to
/// one type (see [`TYPES`]). The candidates come from `search_titles` and `search_text`
/// (sql/04_search.sql), which apply the caller's read right; everything shown is then read
/// through row level security.
///
/// `tag` narrows the results to what carries that tag. The candidate functions do not know
/// tags, so more candidates are asked for ([`TAGGED_CANDIDATES`]) and the tag is applied
/// to them.
pub async fn search(
    conn: &mut PgConnection,
    q: &str,
    kind: &str,
    limit: i64,
    tag: Option<Uuid>,
) -> AppResult<Vec<Hit>> {
    let Some(q) = searchq::parse(q) else {
        return Ok(Vec::new());
    };
    let (title_facets, text_facets) = searchq::facets(kind, &q);
    // More candidates than wanted: direct conversations and spaces that are not
    // navigable are left out below.
    let wanted = if tag.is_some() {
        TAGGED_CANDIDATES
    } else {
        limit * 2
    };
    let titles: Vec<(Uuid, f32)> = if title_facets.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as("select id, score from search_titles($1, $2, $3::int)")
            .bind(&q.text)
            .bind(&title_facets)
            .bind(wanted)
            .fetch_all(&mut *conn)
            .await?
    };
    let text: Vec<(Uuid, f32)> = if text_facets.is_empty() {
        Vec::new()
    } else {
        sqlx::query_as("select id, rank from search_text($1, $2, $3::int)")
            .bind(&q.text)
            .bind(&text_facets)
            .bind(wanted)
            .fetch_all(&mut *conn)
            .await?
    };
    let number: Option<Uuid> = match searchq::ticket_number(&q.text) {
        Some(n) if kind.is_empty() || kind == "ticket" => {
            sqlx::query_scalar(
                "select k.object_id from ticket k join object o on o.id = k.object_id
                 where k.number = $1 and o.deleted_at is null",
            )
            .bind(n)
            .fetch_optional(&mut *conn)
            .await?
        }
        _ => None,
    };
    let found = searchq::merge(number, &titles, &text, wanted as usize);
    let mut hits: Vec<Hit> = if found.is_empty() {
        Vec::new()
    } else {
        // A space among the results is one that can be navigated to (section 1.3).
        let spaces = super::nodes::navigable_spaces(conn).await?;
        let ids: Vec<Uuid> = found.iter().map(|m| m.id).collect();
        let scores: Vec<f32> = found.iter().map(|m| m.score).collect();
        let in_text: Vec<bool> = found.iter().map(|m| m.in_text).collect();
        let sql = format!(
            "select n.id, n.facet,
                    case when k.number is not null then 'T-' || k.number || ' ' || coalesce(n.title, '')
                         else coalesce(n.title, '') end as title,
                    case when h.in_text and x.snippet is not null
                              and position(chr(2) in x.snippet) > 0 then x.snippet end as snippet,
                    c.title as container_title,
                    n.updated_at as changed_at,
                    h.score
             from unnest($2::uuid[], $3::real[], $4::boolean[]) with ordinality
                    as h(id, score, in_text, ord)
             join node n on n.id = h.id
             left join ticket k on k.object_id = n.id
             left join document d on d.object_id = n.id
             left join channel ch on ch.object_id = n.id
             left join node c on c.id = n.container_id
             left join lateral (
               select case when not h.in_text then null
                           when d.object_id is not null then {doc}
                           when k.object_id is not null then {ticket} end as snippet
             ) x on true
             where n.deleted_at is null
               and coalesce(ch.is_direct, false) = false
               and (n.facet <> 'space' or n.id = any($5))
               and not in_templates(n.id)
               and ($7::uuid is null or {tagged})
             order by h.ord
             limit $6",
            tagged = carries("n.id", "$7"),
            doc = headline("d.body"),
            ticket = headline("k.description"),
        );
        sqlx::query_as(sqlx::AssertSqlSafe(sql))
            .bind(&q.text)
            .bind(&ids)
            .bind(&scores)
            .bind(&in_text)
            .bind(&spaces)
            .bind(limit)
            .bind(tag)
            .fetch_all(&mut *conn)
            .await?
    };
    if searchq::with_messages(kind, &q) {
        hits.extend(messages(conn, &q.text, limit, tag).await?);
        // Titles first, then text by rank; the sort is stable, so equal scores keep their order.
        hits.sort_by(|a, b| b.score.total_cmp(&a.score));
        hits.truncate(limit as usize);
    }
    Ok(hits)
}

/// Messages whose text matches, with the page they were posted on.
async fn messages(
    conn: &mut PgConnection,
    q: &str,
    limit: i64,
    tag: Option<Uuid>,
) -> AppResult<Vec<Hit>> {
    type Row = (
        Uuid,
        Option<String>,
        Option<String>,
        OffsetDateTime,
        f32,
        Uuid,
        bool,
    );
    let sql = format!(
        "select m.object_id, {snippet}, p.name, o.created_at, f.rank,
                case when pf.name = 'message' then po.container_id else o.container_id end,
                coalesce(ch.is_direct, false)
         from search_text($1, array['message'], $2::int) f
         join message m on m.object_id = f.id
         join object o on o.id = m.object_id
         join object po on po.id = o.container_id
         join facet_def pf on pf.id = po.facet_id
         left join channel ch
           on ch.object_id = case when pf.name = 'message' then po.container_id else o.container_id end
         left join principal p on p.object_id = o.created_by
         where o.deleted_at is null and po.deleted_at is null
           and ($3::uuid is null or {tagged})
         order by f.rank desc, o.created_at desc
         limit $4",
        snippet = headline("m.body"),
        tagged = carries("m.object_id", "$3"),
    );
    let rows: Vec<Row> = sqlx::query_as(sqlx::AssertSqlSafe(sql))
        .bind(q)
        .bind(if tag.is_some() {
            TAGGED_CANDIDATES
        } else {
            limit
        })
        .bind(tag)
        .bind(limit)
        .fetch_all(&mut *conn)
        .await?;
    let places: Vec<Uuid> = rows.iter().map(|r| r.5).collect();
    let found = super::refs::resolve(conn, &places).await?;
    Ok(rows
        .into_iter()
        .filter_map(|(id, snippet, author, at, rank, place, direct)| {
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
                score: searchq::text_score(rank),
            })
        })
        .collect())
}

/// Recently changed objects the caller can open (empty palette query).
pub async fn recent(conn: &mut PgConnection, limit: i64) -> AppResult<Vec<Hit>> {
    let spaces = super::nodes::navigable_spaces(conn).await?;
    // The blueprints of templates are left out, after the newest have been picked.
    Ok(sqlx::query_as(
        "select * from (
         select n.id, n.facet,
                case when k.number is not null then 'T-' || k.number || ' ' || coalesce(n.title, '')
                     else coalesce(n.title, '') end as title,
                null::text as snippet, c.title as container_title, n.updated_at as changed_at
         from node n
         left join node c on c.id = n.container_id
         left join ticket k on k.object_id = n.id
         left join channel ch on ch.object_id = n.id
         where n.deleted_at is null
           and n.facet in ('space', 'document', 'datatable', 'channel', 'ticket')
           and coalesce(ch.is_direct, false) = false
           and (n.facet <> 'space' or n.id = any($2))
         order by n.updated_at desc, n.id
         limit $1 + 100) r
         where not in_templates(r.id)
         order by r.changed_at desc, r.id
         limit $1",
    )
    .bind(limit)
    .bind(spaces)
    .fetch_all(conn)
    .await?)
}
