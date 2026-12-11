//! References to objects by id: what a mention, a link chip or a "Linked from" entry shows.
//! Everything is looked up under the caller's rights; an id the caller cannot read is
//! simply absent from the result.

use crate::db::AppResult;
use sqlx::PgConnection;
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Debug, Clone)]
pub struct Ref {
    pub id: Uuid,
    /// The facet name; "row" for rows of user tables; "user" or "group" for principals.
    pub facet: String,
    pub title: String,
    /// Where a click leads; None for people.
    pub url: Option<String>,
}

impl Ref {
    pub fn is_person(&self) -> bool {
        self.facet == "user" || self.facet == "group"
    }
}

/// The page URL of an object of a system facet.
pub fn url_of(facet: &str, id: Uuid) -> Option<String> {
    Some(match facet {
        "space" => format!("/s/{id}"),
        "document" => format!("/d/{id}"),
        "datatable" => format!("/t/{id}"),
        "channel" => format!("/c/{id}"),
        "ticket" => format!("/k/{id}"),
        "file" => format!("/f/{id}/page"),
        "tag" => format!("/g/{id}"),
        "template" => format!("/templates/{id}"),
        // Resolved to the page of its source, with the view selected.
        "view" => format!("/v/{id}"),
        // Resolved to the page it was posted on, at the message.
        "message" => format!("/m/{id}"),
        _ => return None,
    })
}

/// Resolves ids to what the caller may see of them.
pub async fn resolve(conn: &mut PgConnection, ids: &[Uuid]) -> AppResult<HashMap<Uuid, Ref>> {
    let mut out = HashMap::new();
    if ids.is_empty() {
        return Ok(out);
    }
    // Navigation nodes and principals.
    type Row = (Uuid, String, String, Option<String>, Option<i64>);
    let rows: Vec<Row> = sqlx::query_as(
        "select n.id, n.facet, coalesce(n.title, ''), p.kind, k.number
         from node n
         left join principal p on p.object_id = n.id
         left join ticket k on k.object_id = n.id
         where n.id = any($1) and n.deleted_at is null",
    )
    .bind(ids)
    .fetch_all(&mut *conn)
    .await?;
    for (id, facet, title, kind, number) in rows {
        let r = match (facet.as_str(), kind.as_deref()) {
            ("principal", Some("group")) => Ref {
                id,
                facet: "group".into(),
                title: if title == "everyone" {
                    "Everyone".into()
                } else {
                    title
                },
                url: None,
            },
            ("principal", _) => Ref {
                id,
                facet: "user".into(),
                title,
                url: None,
            },
            ("ticket", _) => Ref {
                id,
                title: match number {
                    Some(n) => format!("T-{n} {title}"),
                    None => title,
                },
                url: url_of(&facet, id),
                facet,
            },
            _ => Ref {
                id,
                url: url_of(&facet, id),
                facet,
                title,
            },
        };
        out.insert(id, r);
    }
    // Rows of user tables: their title is the primary column of their table.
    let missing: Vec<Uuid> = ids
        .iter()
        .copied()
        .filter(|i| !out.contains_key(i))
        .collect();
    if missing.is_empty() {
        return Ok(out);
    }
    let rows: Vec<(Uuid, Uuid)> = sqlx::query_as(
        "select o.id, f.owner_object
         from object o join facet_def f on f.id = o.facet_id
         where o.id = any($1) and o.deleted_at is null and not f.is_system
           and f.owner_object is not null",
    )
    .bind(&missing)
    .fetch_all(&mut *conn)
    .await?;
    for (id, table) in rows {
        let title = super::tables::title_of_row(conn, id)
            .await?
            .unwrap_or_default();
        out.insert(
            id,
            Ref {
                id,
                facet: "row".into(),
                title,
                url: Some(format!("/t/{table}/r/{id}")),
            },
        );
    }
    // Messages: shown by their first words, opened where they were posted.
    let missing: Vec<Uuid> = ids
        .iter()
        .copied()
        .filter(|i| !out.contains_key(i))
        .collect();
    if missing.is_empty() {
        return Ok(out);
    }
    let rows: Vec<(Uuid, String)> = sqlx::query_as(
        "select m.object_id, left(m.body, 80)
         from message m join object o on o.id = m.object_id
         where m.object_id = any($1) and o.deleted_at is null",
    )
    .bind(&missing)
    .fetch_all(&mut *conn)
    .await?;
    for (id, text) in rows {
        let title = text.lines().next().unwrap_or_default().to_string();
        out.insert(
            id,
            Ref {
                id,
                facet: "message".into(),
                title: if title.is_empty() {
                    "Message".into()
                } else {
                    title
                },
                url: Some(format!("/m/{id}")),
            },
        );
    }
    Ok(out)
}

/// One group of the "Linked from" section.
#[derive(Debug, Clone)]
pub struct Links {
    /// mention, embed, relation, derived (made from this), source (this was made from).
    pub kind: &'static str,
    pub items: Vec<Ref>,
}

/// What links to an object, as far as the caller can read it, grouped by kind: where it
/// is mentioned, where it (or one of its views) is embedded, the rows related to it, what
/// was made from it, and what it was made from.
pub async fn linked_from(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<Links>> {
    // Row level security shows an edge when its source is readable; deleted sources and
    // the object itself are left out here.
    let edges: Vec<(Uuid, String)> = sqlx::query_as(
        "select e.src, e.kind
         from edge e join object o on o.id = e.src
         where o.deleted_at is null and e.src <> $1
           and (e.dst = $1
                or (e.kind = 'embed'
                    and e.dst in (select v.object_id from saved_view v where v.source = $1)))
         union
         select e.dst, 'source'
         from edge e join object o on o.id = e.dst
         where e.src = $1 and e.kind = 'derived' and o.deleted_at is null
         order by 1
         limit 200",
    )
    .bind(id)
    .fetch_all(&mut *conn)
    .await?;
    if edges.is_empty() {
        return Ok(Vec::new());
    }
    let ids: Vec<Uuid> = edges.iter().map(|e| e.0).collect();
    let found = resolve(conn, &ids).await?;
    let mut out = Vec::new();
    for kind in ["mention", "embed", "relation", "derived", "source"] {
        let mut items: Vec<Ref> = edges
            .iter()
            .filter(|e| e.1 == kind)
            .filter_map(|e| found.get(&e.0).cloned())
            .filter(|r| !r.is_person())
            .collect();
        items.dedup_by_key(|r| r.id);
        if !items.is_empty() {
            out.push(Links { kind, items });
        }
    }
    Ok(out)
}

/// The names of the given ids as the caller sees them (for plain-text projections).
pub async fn names(
    conn: &mut PgConnection,
    ids: &[Uuid],
) -> AppResult<crate::model::content::Labels> {
    Ok(resolve(conn, ids)
        .await?
        .into_iter()
        .map(|(id, r)| {
            let label = crate::model::content::Label {
                text: r.title,
                facet: r.facet,
            };
            (id, label)
        })
        .collect())
}

/// A suggestion of the "@" menu.
#[derive(sqlx::FromRow, serde::Serialize, Debug, Clone)]
pub struct Suggestion {
    pub id: Uuid,
    pub facet: String,
    pub title: String,
    pub hint: String,
}

fn like(q: &str) -> String {
    format!(
        "%{}%",
        q.replace('\\', "\\\\")
            .replace('%', "\\%")
            .replace('_', "\\_")
    )
}

/// What "@" offers for a query: people and groups first, then documents, tables, tickets,
/// channels and files by title. Only what the caller can read.
pub async fn suggest(conn: &mut PgConnection, q: &str) -> AppResult<Vec<Suggestion>> {
    let q = q.trim();
    let pattern = like(q);
    let mut out: Vec<Suggestion> = sqlx::query_as(
        "select p.object_id as id,
                case when p.kind = 'group' then 'group' else 'user' end as facet,
                case when p.name = 'everyone' then 'Everyone' else p.name end as title,
                case when p.kind = 'group' then 'Group' else '' end as hint
         from principal p join object o on o.id = p.object_id
         where o.deleted_at is null and p.name ilike $1
         order by (p.kind = 'group'), (lower(p.name) = lower($2)) desc,
                  (p.name ilike $2 || '%') desc, lower(p.name)
         limit 6",
    )
    .bind(&pattern)
    .bind(q)
    .fetch_all(&mut *conn)
    .await?;
    if q.is_empty() {
        return Ok(out);
    }
    let objects: Vec<Suggestion> = sqlx::query_as(
        "select n.id, n.facet,
                case when k.number is not null then 'T-' || k.number || ' ' || n.title
                     else coalesce(n.title, '') end as title,
                case n.facet when 'document' then 'Document' when 'datatable' then 'Table'
                     when 'ticket' then 'Ticket' when 'channel' then 'Channel'
                     when 'file' then 'File' else 'Space' end as hint
         from node n
         left join ticket k on k.object_id = n.id
         left join channel c on c.object_id = n.id
         where n.deleted_at is null
           and n.facet in ('document', 'datatable', 'ticket', 'channel', 'file')
           and coalesce(c.is_direct, false) = false
           and (n.title ilike $1 or ('T-' || k.number) ilike $1)
           and not in_templates(n.id)
         order by (lower(n.title) = lower($2)) desc, (n.title ilike $2 || '%') desc,
                  n.created_at desc
         limit 8",
    )
    .bind(&pattern)
    .bind(q)
    .fetch_all(&mut *conn)
    .await?;
    out.extend(objects);
    Ok(out)
}
