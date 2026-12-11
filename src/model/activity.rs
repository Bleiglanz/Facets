//! The activity list of an object, from the `op` log.

use crate::db::AppResult;
use serde_json::Value;
use sqlx::PgConnection;
use time::OffsetDateTime;
use uuid::Uuid;

#[derive(sqlx::FromRow, Debug, Clone)]
pub struct Entry {
    pub ts: OffsetDateTime,
    pub actor: Uuid,
    pub actor_name: Option<String>,
    pub kind: String,
    pub column_name: Option<String>,
    pub old: Option<Value>,
    pub new: Option<Value>,
    pub state_name: Option<String>,
    pub principal_name: Option<String>,
    pub place_title: Option<String>,
    /// The entry is about a comment posted on the object.
    pub is_comment: bool,
    /// What a relation or choice column was set to: the titles of the targets the caller
    /// can read (the assignee of a ticket), or the label of the option.
    pub person_name: Option<String>,
    /// For "derive": what was made from the object ("ticket", "document").
    pub made_facet: Option<String>,
}

pub async fn list(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<Entry>> {
    Ok(sqlx::query_as(
        "select op.ts, op.actor, p.name as actor_name, op.kind, c.name as column_name,
                op.old, op.new,
                ws.name as state_name,
                gp.name as principal_name,
                pl.title as place_title,
                op.object_id <> $1 as is_comment,
                case when op.kind = 'set' and c.kind in ('relation', 'file')
                          and jsonb_typeof(op.new) = 'array' then
                       (select string_agg(nullif(t.title, ''), ', ' order by x.ord)
                        from jsonb_array_elements_text(op.new) with ordinality x (id, ord)
                        join object t on t.id = x.id::uuid)
                     when op.kind = 'set' and c.kind = 'choice' and jsonb_typeof(op.new) = 'number' then
                       (select ch.label from column_choice ch where ch.id = (op.new #>> '{}')::int)
                     when op.kind = 'set' and op.column_id is null
                          and jsonb_typeof(op.new -> 'tags') = 'array' then
                       -- The tags the caller can read; row level security hides the rest.
                       (select string_agg(tg.name, ', ' order by x.ord)
                        from jsonb_array_elements_text(op.new -> 'tags') with ordinality x (id, ord)
                        join tag tg on tg.object_id = x.id::uuid)
                end as person_name,
                df.name as made_facet
         from op
         left join principal p on p.object_id = op.actor
         left join column_def c on c.id = op.column_id
         left join object o on o.id = op.object_id
         left join workflow_state ws on op.kind = 'state' and ws.workflow_id = o.workflow_id
              and ws.id = case when op.kind = 'state' then (op.new #>> '{}')::int end
         left join principal gp on op.kind = 'acl'
              and gp.object_id = case when op.kind = 'acl' then (op.new ->> 'principal')::uuid end
         left join node pl on op.kind = 'move'
              and pl.id = case when op.kind = 'move' then (op.new #>> '{}')::uuid end
         left join object dob on op.kind = 'derive'
              and dob.id = case when (op.new #>> '{}') ~ '^[0-9a-f]{8}(-[0-9a-f]{4}){3}-[0-9a-f]{12}$'
                                then (op.new #>> '{}')::uuid end
         left join facet_def df on df.id = dob.facet_id
         -- A cast is evaluated only inside its CASE: the values of other kinds are not numbers
         -- or ids.
         where op.object_id = $1
            -- Comments are objects of their own: their posting belongs to this list.
            or (op.kind = 'create' and op.object_id in (
                  select m.id from object m join facet_def mf on mf.id = m.facet_id
                  where m.container_id = $1 and mf.name = 'message'))
         order by op.ts desc, op.seq desc
         limit 100",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

/// A value that says "empty": none, null, or a list without entries.
fn nothing(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::Array(a)) => a.is_empty(),
        _ => false,
    }
}

/// What happened, in words ("changed Title", "moved to Projects", …).
pub fn describe(e: &Entry) -> String {
    match e.kind.as_str() {
        "create" if e.is_comment => "posted a comment".into(),
        "create" => "created this".into(),
        "set" => match (&e.column_name, &e.person_name) {
            (Some(c), Some(who)) if c == "Assignee" => format!("assigned to {who}"),
            (Some(c), None) if c == "Assignee" && nothing(e.new.as_ref()) => {
                "removed the assignee".into()
            }
            (Some(c), Some(who)) => format!("set {c} to {who}"),
            (Some(c), None) => format!("changed {c}"),
            (None, names) if e.new.as_ref().is_some_and(|n| n.get("tags").is_some()) => match names
            {
                Some(names) => format!("set the tags to {names}"),
                None if nothing(e.new.as_ref().and_then(|n| n.get("tags"))) => {
                    "removed the tags".into()
                }
                None => "changed the tags".into(),
            },
            (None, _) => "changed a value".into(),
        },
        "derive" => match e.made_facet.as_deref() {
            Some("ticket") => "made a ticket from this".into(),
            Some("document") => "made a document from this".into(),
            _ => "made something from this".into(),
        },
        "text_version" => match e.column_name.as_deref() {
            Some("Body") | None => "edited the text".into(),
            Some(c) => format!("edited {c}"),
        },
        "delete" => "moved this to the trash".into(),
        "restore" => "restored this from the trash".into(),
        "move" => match &e.place_title {
            Some(t) if !t.is_empty() => format!("moved this to {t}"),
            _ => "moved this".into(),
        },
        "state" => match &e.state_name {
            Some(s) => format!("set state to {s}"),
            None => "changed the state".into(),
        },
        "acl" => {
            let new = e.new.as_ref();
            if new.and_then(Value::as_str) == Some("override") {
                "gave this its own access settings".into()
            } else if let Some(inh) = new.and_then(|v| v.get("inherits")).and_then(Value::as_bool) {
                if inh {
                    "turned inherited access back on".into()
                } else {
                    "restricted access".into()
                }
            } else if let Some(r) = new.and_then(|v| v.get("rights")).and_then(Value::as_i64) {
                let who = e.principal_name.clone().unwrap_or_else(|| "someone".into());
                if r == 0 {
                    format!("removed access for {who}")
                } else {
                    format!(
                        "gave {who} {}",
                        super::sharing::level_label(r as i32).to_lowercase()
                    )
                }
            } else {
                "changed access".into()
            }
        }
        other => other.to_string(),
    }
}
