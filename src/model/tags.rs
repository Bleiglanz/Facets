//! Tags: labels that apply to any object (implementation4.md, item 3).
//!
//! A tag is an object of facet `tag` that lives in a space; that an object carries it is an
//! edge of kind 'tag'. The database decides everything: `tag` is read through row level
//! security (a tag of a space the caller cannot read is not there), `tag_create` and
//! `tags_set` check the rights, and `tags_set` keeps the tags it was not shown.

use crate::db::{AppError, AppResult};
use serde::{Deserialize, Serialize};
use sqlx::PgConnection;
use std::collections::HashMap;
use time::OffsetDateTime;
use uuid::Uuid;

/// The colours a tag can have: those of the options of a select column.
pub use crate::model::rowsql::CHOICE_COLORS as COLORS;

/// The most tags one object carries.
pub const MAX_TAGS: usize = 50;

#[derive(sqlx::FromRow, Serialize, Deserialize, Clone, Debug, PartialEq)]
pub struct Tag {
    pub id: Uuid,
    pub name: String,
    pub color: String,
}

/// The tags of an object that the caller can read, in their order.
pub async fn of(conn: &mut PgConnection, obj: Uuid) -> AppResult<Vec<Tag>> {
    Ok(sqlx::query_as(
        "select t.object_id as id, t.name, t.color
         from edge e join tag t on t.object_id = e.dst
         where e.src = $1 and e.kind = 'tag' and t.live
         order by e.position, t.object_id",
    )
    .bind(obj)
    .fetch_all(conn)
    .await?)
}

/// The same for several objects at once (the messages of a page).
pub async fn of_many(conn: &mut PgConnection, objs: &[Uuid]) -> AppResult<HashMap<Uuid, Vec<Tag>>> {
    let mut map: HashMap<Uuid, Vec<Tag>> = HashMap::new();
    if objs.is_empty() {
        return Ok(map);
    }
    let rows: Vec<(Uuid, Uuid, String, String)> = sqlx::query_as(
        "select e.src, t.object_id, t.name, t.color
         from edge e join tag t on t.object_id = e.dst
         where e.src = any($1) and e.kind = 'tag' and t.live
         order by e.src, e.position, t.object_id",
    )
    .bind(objs)
    .fetch_all(conn)
    .await?;
    for (src, id, name, color) in rows {
        map.entry(src).or_default().push(Tag { id, name, color });
    }
    Ok(map)
}

/// What the tag line of an object needs besides its tags.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    /// May the caller change the object's tags? Write on the object; for a message, its
    /// author. The database decides again in `tags_set`.
    pub editable: bool,
    /// The space the object lies in: where a tag made on the fly is created.
    pub space: Option<Uuid>,
    /// A message shows its tags below its text, and is tagged from its toolbar.
    pub message: bool,
}

pub async fn place(conn: &mut PgConnection, obj: Uuid) -> AppResult<Option<Place>> {
    let row: Option<(String, i32, bool, Option<Uuid>)> = sqlx::query_as(
        "with recursive up as (
           select o.id, o.container_id, o.facet_id, 0 as depth from object o where o.id = $1
           union all
           select o.id, o.container_id, o.facet_id, up.depth + 1
           from object o join up on o.id = up.container_id where up.depth < 64
         )
         select f.name, my_rights(o.id), o.created_by = app_principal(),
                (select up.id from up where up.facet_id = facet('space') order by up.depth limit 1)
         from object o join facet_def f on f.id = o.facet_id
         where o.id = $1 and o.deleted_at is null",
    )
    .bind(obj)
    .fetch_optional(conn)
    .await?;
    Ok(row.map(|(facet, rights, mine, space)| Place {
        editable: may_tag(&facet, rights, mine),
        space,
        message: facet == "message",
    }))
}

/// The rule of `tags_set`, for what the interface offers.
pub fn may_tag(facet: &str, rights: i32, author: bool) -> bool {
    match facet {
        "tag" => false,
        "message" => author && rights & 2 != 0,
        _ => rights & 4 != 0,
    }
}

#[derive(sqlx::FromRow, Serialize, Clone, Debug)]
pub struct TagOption {
    pub id: Uuid,
    pub name: String,
    pub color: String,
    /// The space the tag lives in, shown when it is not the current one.
    pub space: Uuid,
    pub space_title: String,
}

/// The tags the caller can read whose name contains `q`, those of the space `near` first.
pub async fn options(
    conn: &mut PgConnection,
    q: &str,
    near: Option<Uuid>,
    limit: i64,
) -> AppResult<Vec<TagOption>> {
    let q: String = q.trim().trim_start_matches('#').chars().take(50).collect();
    Ok(sqlx::query_as(
        "select t.object_id as id, t.name, t.color, t.space, coalesce(s.title, '') as space_title
         from tag t join object s on s.id = t.space
         where t.live and s.deleted_at is null
           and ($1 = '' or t.name ilike '%' || $1 || '%')
         order by (t.space is distinct from $2), (lower(t.name) = lower($3)) desc,
                  (t.name ilike $1 || '%') desc, lower(t.name), t.object_id
         limit $4",
    )
    .bind(crate::model::rowsql::like_escape(&q))
    .bind(near)
    .bind(&q)
    .bind(limit)
    .fetch_all(conn)
    .await?)
}

/// A name as it is stored: trimmed, one line, without a number sign, 50 characters at most.
pub fn clean_name(name: &str) -> AppResult<String> {
    let name = name.trim().trim_start_matches('#').trim();
    if name.is_empty() {
        return Err(AppError::Rule("A tag needs a name".into()));
    }
    if name.chars().count() > 50 {
        return Err(AppError::Rule(
            "A tag name has 50 characters at most".into(),
        ));
    }
    if name.chars().any(|c| c == '#' || c.is_control()) {
        return Err(AppError::Rule(
            "A tag name is one line without a number sign".into(),
        ));
    }
    Ok(name.to_string())
}

pub fn clean_color(color: Option<&str>) -> AppResult<&'static str> {
    let color = color.unwrap_or("gray");
    COLORS
        .iter()
        .find(|c| **c == color)
        .copied()
        .ok_or_else(|| AppError::BadRequest("unknown colour".into()))
}

/// A new tag in `space`, or the one of that name that is there already.
pub async fn create(
    conn: &mut PgConnection,
    space: Uuid,
    name: &str,
    color: Option<&str>,
) -> AppResult<Tag> {
    let name = clean_name(name)?;
    let color = clean_color(color)?;
    let id: Uuid = sqlx::query_scalar("select tag_create($1, $2, $3)")
        .bind(space)
        .bind(&name)
        .bind(color)
        .fetch_one(&mut *conn)
        .await?;
    Ok(
        sqlx::query_as("select object_id as id, name, color from tag where object_id = $1")
            .bind(id)
            .fetch_one(conn)
            .await?,
    )
}

/// Replaces the tags of an object by those the caller chose.
pub async fn set(conn: &mut PgConnection, obj: Uuid, tags: &[Uuid]) -> AppResult<()> {
    if tags.len() > MAX_TAGS {
        return Err(AppError::Rule(format!(
            "An object carries {MAX_TAGS} tags at most"
        )));
    }
    sqlx::query("select tags_set($1, $2)")
        .bind(obj)
        .bind(tags)
        .execute(conn)
        .await?;
    Ok(())
}

/// Renames and recolours a tag: a direct update, which row level security allows to
/// whoever may write in the tag's space.
pub async fn update(
    conn: &mut PgConnection,
    id: Uuid,
    name: &str,
    color: Option<&str>,
) -> AppResult<()> {
    let name = clean_name(name)?;
    let color = clean_color(color)?;
    let done = sqlx::query("update tag set name = $2, color = $3 where object_id = $1 and live")
        .bind(id)
        .bind(&name)
        .bind(color)
        .execute(conn)
        .await?;
    if done.rows_affected() == 0 {
        return Err(AppError::NotFound);
    }
    Ok(())
}

#[derive(sqlx::FromRow, Clone, Debug)]
pub struct TagPage {
    pub id: Uuid,
    pub name: String,
    pub color: String,
    pub space: Uuid,
    pub space_title: String,
    pub rights: i32,
    /// The tag's space holds parts the caller cannot read, so the list may be incomplete.
    pub incomplete: bool,
}

pub async fn get(conn: &mut PgConnection, id: Uuid) -> AppResult<Option<TagPage>> {
    Ok(sqlx::query_as(
        "select t.object_id as id, t.name, t.color, t.space, coalesce(s.title, '') as space_title,
                my_rights(t.object_id) as rights, scope_incomplete(t.space) as incomplete
         from tag t join object s on s.id = t.space
         where t.object_id = $1 and t.live",
    )
    .bind(id)
    .fetch_optional(conn)
    .await?)
}

/// Something that carries a tag.
#[derive(sqlx::FromRow, Clone, Debug)]
pub struct Tagged {
    pub id: Uuid,
    /// The facet's name; "row" for a row of any table.
    pub kind: String,
    pub title: String,
    pub container_id: Option<Uuid>,
    /// Where it lies: the table of a row, the channel of a message, the space of the rest.
    pub place: String,
    pub changed_at: OffsetDateTime,
}

/// The most entries a tag page lists.
pub const PAGE_LIMIT: i64 = 500;

/// Everything the caller can read that carries the tag, newest change first. Row level
/// security on `object` leaves out the rest; deleted objects are filtered here.
pub async fn tagged(conn: &mut PgConnection, tag: Uuid) -> AppResult<Vec<Tagged>> {
    Ok(sqlx::query_as(
        "select o.id, case when f.is_system then f.name else 'row' end as kind,
                case when f.name = 'message'
                     then coalesce((select left(m.body, 160) from message m where m.object_id = o.id), '')
                     else coalesce(o.title, '') end as title,
                o.container_id, coalesce(c.title, '') as place,
                coalesce(o.updated_at, o.created_at) as changed_at
         from edge e
         join object o on o.id = e.src
         join facet_def f on f.id = o.facet_id
         left join object c on c.id = o.container_id
         where e.dst = $1 and e.kind = 'tag' and o.deleted_at is null
         order by coalesce(o.updated_at, o.created_at) desc, o.id
         limit $2",
    )
    .bind(tag)
    .bind(PAGE_LIMIT)
    .fetch_all(conn)
    .await?)
}

/// The kinds of a tag page in the order they are shown, with their headings.
pub const KINDS: [(&str, &str); 9] = [
    ("document", "Documents"),
    ("ticket", "Tickets"),
    ("row", "Rows"),
    ("message", "Messages"),
    ("file", "Files"),
    ("datatable", "Tables"),
    ("channel", "Channels"),
    ("space", "Spaces"),
    ("view", "Views"),
];

/// The entries of a tag page grouped by kind, in the order of [`KINDS`]; each group keeps
/// the order it came in (newest change first). A kind that is not listed comes last.
pub fn grouped(items: Vec<Tagged>) -> Vec<(&'static str, Vec<Tagged>)> {
    let mut groups: Vec<(&'static str, Vec<Tagged>)> = KINDS
        .iter()
        .map(|(_, label)| (*label, Vec::new()))
        .collect();
    groups.push(("Other", Vec::new()));
    for item in items {
        let at = KINDS
            .iter()
            .position(|(k, _)| *k == item.kind)
            .unwrap_or(KINDS.len());
        groups[at].1.push(item);
    }
    groups.retain(|(_, list)| !list.is_empty());
    groups
}

#[derive(sqlx::FromRow, Clone, Debug)]
pub struct Counted {
    pub id: Uuid,
    pub name: String,
    pub color: String,
    /// How many objects the caller can read carry it.
    pub count: i64,
}

/// The tags of a space with how often each is used, by name.
pub async fn in_space(conn: &mut PgConnection, space: Uuid) -> AppResult<Vec<Counted>> {
    Ok(sqlx::query_as(
        "select t.object_id as id, t.name, t.color,
                (select count(*) from edge e join object o on o.id = e.src
                 where e.dst = t.object_id and e.kind = 'tag' and o.deleted_at is null) as count
         from tag t
         where t.space = $1 and t.live
         order by lower(t.name), t.object_id",
    )
    .bind(space)
    .fetch_all(conn)
    .await?)
}

/// `#name` typed into the palette: the rest is a tag name.
pub fn palette_query(q: &str) -> Option<&str> {
    q.trim().strip_prefix('#').map(str::trim)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_trimmed_one_line_and_without_a_number_sign() {
        assert_eq!(clean_name("  #urgent ").unwrap(), "urgent");
        assert_eq!(clean_name("two words").unwrap(), "two words");
        for bad in ["", "  ", "#", "a#b", "a\nb"] {
            assert!(matches!(clean_name(bad), Err(AppError::Rule(_))), "{bad:?}");
        }
        assert!(clean_name(&"x".repeat(50)).is_ok());
        assert!(matches!(
            clean_name(&"x".repeat(51)),
            Err(AppError::Rule(_))
        ));
    }

    #[test]
    fn colours_are_those_of_select_options() {
        assert_eq!(clean_color(None).unwrap(), "gray");
        assert_eq!(clean_color(Some("teal")).unwrap(), "teal");
        assert!(matches!(
            clean_color(Some("#fff")),
            Err(AppError::BadRequest(_))
        ));
    }

    #[test]
    fn who_may_tag_what() {
        // Write on the object.
        assert!(may_tag("document", 7, false));
        assert!(!may_tag("document", 3, true));
        // A message: its author, who can still comment there.
        assert!(may_tag("message", 3, true));
        assert!(!may_tag("message", 15, false));
        assert!(!may_tag("message", 1, true));
        // A tag carries no tags.
        assert!(!may_tag("tag", 15, true));
    }

    #[test]
    fn the_palette_reads_a_number_sign_as_a_tag_name() {
        assert_eq!(palette_query(" #urg "), Some("urg"));
        assert_eq!(palette_query("#"), Some(""));
        assert_eq!(palette_query("urgent #1"), None);
    }

    #[test]
    fn a_tag_page_groups_by_kind_in_a_fixed_order() {
        let item = |kind: &str, title: &str| Tagged {
            id: Uuid::nil(),
            kind: kind.into(),
            title: title.into(),
            container_id: None,
            place: String::new(),
            changed_at: OffsetDateTime::UNIX_EPOCH,
        };
        let groups = grouped(vec![
            item("message", "m1"),
            item("row", "r1"),
            item("document", "d1"),
            item("principal", "p1"),
            item("row", "r2"),
        ]);
        let shape: Vec<(&str, Vec<&str>)> = groups
            .iter()
            .map(|(label, items)| (*label, items.iter().map(|i| i.title.as_str()).collect()))
            .collect();
        assert_eq!(
            shape,
            vec![
                ("Documents", vec!["d1"]),
                ("Rows", vec!["r1", "r2"]),
                ("Messages", vec!["m1"]),
                ("Other", vec!["p1"]),
            ]
        );
        assert!(grouped(Vec::new()).is_empty());
    }
}
