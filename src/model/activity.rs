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
}

pub async fn list(conn: &mut PgConnection, id: Uuid) -> AppResult<Vec<Entry>> {
    Ok(sqlx::query_as(
        "select op.ts, op.actor, p.name as actor_name, op.kind, c.name as column_name,
                op.old, op.new,
                ws.name as state_name,
                gp.name as principal_name,
                pl.title as place_title
         from op
         left join principal p on p.object_id = op.actor
         left join column_def c on c.id = op.column_id
         left join object o on o.id = op.object_id
         left join workflow_state ws on op.kind = 'state' and ws.workflow_id = o.workflow_id
                                     and ws.id = (op.new #>> '{}')::int
         left join principal gp on op.kind = 'acl' and gp.object_id = (op.new ->> 'principal')::uuid
         left join node pl on op.kind = 'move' and pl.id = (op.new #>> '{}')::uuid
         where op.object_id = $1
         order by op.ts desc, op.seq desc
         limit 100",
    )
    .bind(id)
    .fetch_all(conn)
    .await?)
}

/// What happened, in words ("changed Title", "moved to Projects", …).
pub fn describe(e: &Entry) -> String {
    match e.kind.as_str() {
        "create" => "created this".into(),
        "set" => match &e.column_name {
            Some(c) => format!("changed {c}"),
            None => "changed a value".into(),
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
