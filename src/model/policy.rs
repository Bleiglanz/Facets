//! Rules about rights, spaces, workflows and notifications as pure functions.
//!
//! The database enforces all of this (row level security, `workflow_save`, `state_set`,
//! `notification_add`); nothing here replaces a check there. These functions decide what
//! the interface offers and give an early, readable refusal, and they state each rule in
//! one place where it can be tested without a database.

use serde_json::Value;
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

// ---------------------------------------------------------------------------
// Rights
// ---------------------------------------------------------------------------

/// The bits of a rights mask.
pub const READ: i32 = 1;
pub const COMMENT_BIT: i32 = 2;
pub const WRITE: i32 = 4;
pub const ADMIN: i32 = 8;

/// The levels a share dialog offers: each includes the ones before it.
pub const VIEW: i32 = 1;
pub const COMMENT: i32 = 3;
pub const EDIT: i32 = 7;
pub const FULL: i32 = 15;
pub const LEVELS: [i32; 4] = [VIEW, COMMENT, EDIT, FULL];

/// The level a rights mask is shown as: that of its highest bit.
pub fn level_of(rights: i32) -> i32 {
    if rights & ADMIN != 0 {
        FULL
    } else if rights & WRITE != 0 {
        EDIT
    } else if rights & COMMENT_BIT != 0 {
        COMMENT
    } else {
        VIEW
    }
}

pub fn level_label(rights: i32) -> &'static str {
    match level_of(rights) {
        FULL => "Full access",
        EDIT => "Can edit",
        COMMENT => "Can comment",
        _ => "Can view",
    }
}

/// The mask to grant for a level chosen in the share dialog; 0 removes the entry.
/// Anything else is not a level.
pub fn grant_mask(level: i32) -> Option<i32> {
    (level == 0 || LEVELS.contains(&level)).then_some(level)
}

/// What a rights mask lets its holder do in the interface.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Controls {
    /// Change content: title, text, cells, files.
    pub edit: bool,
    /// Write comments and messages.
    pub comment: bool,
    /// Change structure: columns of a table, workflows of a space.
    pub schema: bool,
    /// Open the share dialog's controls and change who has access.
    pub share: bool,
}

pub fn controls(rights: i32) -> Controls {
    Controls {
        edit: rights & WRITE != 0,
        comment: rights & COMMENT_BIT != 0,
        schema: rights & ADMIN != 0,
        share: rights & ADMIN != 0,
    }
}

pub fn can_read(rights: i32) -> bool {
    rights & READ != 0
}

// ---------------------------------------------------------------------------
// Navigable spaces
// ---------------------------------------------------------------------------

/// The system spaces that hold people, direct messages and templates. They are spaces in
/// the data model and never places to navigate to, file things in or pick from.
pub const HIDDEN_SPACES: [&str; 3] = ["directory", "direct", "templates"];

/// A space as the navigable-spaces rule sees it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpaceInfo {
    pub id: Uuid,
    pub container: Option<Uuid>,
    /// The caller may read it. (The database returns only such rows; the rule states it
    /// all the same, so that it does not depend on who asks, the master included.)
    pub readable: bool,
    pub deleted: bool,
    /// Its name in `core_ref`, when it is a system space.
    pub core_ref: Option<String>,
}

/// The one rule for which spaces can be navigated to (implementation3.md section 1.3):
/// readable, not deleted, and neither the directory nor the direct-message space nor
/// anything inside one of them or inside a deleted space. The answer keeps the order of
/// `spaces`. It is the same for the master: seeing everything does not make the
/// directory a place.
pub fn navigable(spaces: &[SpaceInfo]) -> Vec<Uuid> {
    let by_id: HashMap<Uuid, &SpaceInfo> = spaces.iter().map(|s| (s.id, s)).collect();
    let hidden = |s: &SpaceInfo| {
        s.deleted
            || s.core_ref
                .as_deref()
                .is_some_and(|r| HIDDEN_SPACES.contains(&r))
    };
    spaces
        .iter()
        .filter(|s| {
            if !s.readable || hidden(s) {
                return false;
            }
            // Up the tree, as far as it is known; a cycle (which the database forbids)
            // ends the walk instead of hanging it.
            let mut seen = HashSet::from([s.id]);
            let mut at = s.container;
            while let Some(id) = at {
                let Some(parent) = by_id.get(&id) else { break };
                if hidden(parent) || !seen.insert(id) {
                    return false;
                }
                at = parent.container;
            }
            true
        })
        .map(|s| s.id)
        .collect()
}

// ---------------------------------------------------------------------------
// Workflows
// ---------------------------------------------------------------------------

pub const CATEGORIES: [&str; 3] = ["open", "active", "done"];

/// A state of a workflow as stored, with how many objects are in it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StoredState {
    pub id: i32,
    pub name: String,
    pub in_use: i64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StateDef {
    /// None: a new state.
    pub id: Option<i32>,
    pub name: String,
    pub category: String,
    pub initial: bool,
    /// Its place in the workflow, from 1, in the order given.
    pub position: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TransitionDef {
    pub from: String,
    pub to: String,
    pub right: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Definition {
    pub id: Option<i32>,
    pub name: String,
    pub states: Vec<StateDef>,
    pub transitions: Vec<TransitionDef>,
}

fn int(v: Option<&Value>) -> Result<Option<i32>, ()> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_i64()
            .and_then(|n| i32::try_from(n).ok())
            .map(Some)
            .ok_or(()),
        Some(Value::String(s)) => s.trim().parse().map(Some).map_err(|_| ()),
        Some(_) => Err(()),
    }
}

fn text(v: Option<&Value>) -> String {
    v.and_then(Value::as_str)
        .unwrap_or_default()
        .trim()
        .to_string()
}

/// Checks a workflow definition as `workflow_save` does, against the states stored for
/// it (`stored` is empty for a new workflow). The messages are those of the database.
///
/// `{id?, name, states: [{id?, name, category, initial}], transitions: [{from, to, right}]}`;
/// transitions name their states.
pub fn check_definition(def: &Value, stored: &[StoredState]) -> Result<Definition, String> {
    let id = int(def.get("id")).map_err(|_| "no such workflow".to_string())?;
    let name = text(def.get("name"));
    if name.is_empty() {
        return Err("a workflow needs a name".into());
    }
    let states = match def.get("states") {
        Some(Value::Array(a)) if !a.is_empty() => a,
        _ => return Err("a workflow needs at least one state".into()),
    };
    if states
        .iter()
        .filter(|s| s.get("initial").and_then(Value::as_bool).unwrap_or(false))
        .count()
        != 1
    {
        return Err("exactly one state must be the initial one".into());
    }
    let mut out = Vec::with_capacity(states.len());
    let mut names = HashSet::new();
    let mut ids = HashSet::new();
    for (i, s) in states.iter().enumerate() {
        let state_name = text(s.get("name"));
        if state_name.is_empty() {
            return Err("every state needs a name".into());
        }
        if !names.insert(state_name.clone()) {
            return Err("state names must be different".into());
        }
        let category = text(s.get("category"));
        if !CATEGORIES.contains(&category.as_str()) {
            return Err("the category of a state is open, active or done".into());
        }
        let state_id = int(s.get("id")).map_err(|_| "unknown state id".to_string())?;
        if let Some(k) = state_id
            && (!stored.iter().any(|st| st.id == k) || !ids.insert(k))
        {
            return Err("unknown state id".into());
        }
        out.push(StateDef {
            id: state_id,
            name: state_name,
            category,
            initial: s.get("initial").and_then(Value::as_bool).unwrap_or(false),
            position: i + 1,
        });
    }
    // A state that is left out is removed, which only an unused state can be.
    for st in stored {
        if !ids.contains(&st.id) && st.in_use > 0 {
            return Err(format!(
                "the state \"{}\" is in use by {} object(s) and cannot be removed",
                st.name, st.in_use
            ));
        }
    }
    let mut transitions = Vec::new();
    let list = match def.get("transitions") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(a)) => a.as_slice(),
        Some(_) => return Err("a transition needs two different, known states".into()),
    };
    for t in list {
        let right = match int(t.get("right")) {
            Ok(None) => WRITE,
            Ok(Some(r)) if [READ, COMMENT_BIT, WRITE, ADMIN].contains(&r) => r,
            _ => return Err("the right of a transition is read, comment, write or admin".into()),
        };
        let (from, to) = (text(t.get("from")), text(t.get("to")));
        if from == to || !names.contains(&from) || !names.contains(&to) {
            return Err("a transition needs two different, known states".into());
        }
        let t = TransitionDef { from, to, right };
        // The same pair twice: the first one counts.
        if !transitions
            .iter()
            .any(|x: &TransitionDef| x.from == t.from && x.to == t.to)
        {
            transitions.push(t);
        }
    }
    Ok(Definition {
        id,
        name,
        states: out,
        transitions,
    })
}

/// A transition of a workflow, by state id.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Step {
    pub from: i32,
    pub to: i32,
    /// The right the mover needs on the object.
    pub right: i32,
}

/// The states an object in `state` can be moved to by someone holding `rights` on it, in
/// the order of `order` (the workflow's states). This is what the board dims and the
/// state menu lists; `state_set` decides.
pub fn allowed_targets(steps: &[Step], order: &[i32], state: Option<i32>, rights: i32) -> Vec<i32> {
    let Some(state) = state else {
        return Vec::new();
    };
    order
        .iter()
        .copied()
        .filter(|to| {
            *to != state
                && steps
                    .iter()
                    .any(|s| s.from == state && s.to == *to && rights & s.right != 0)
        })
        .collect()
}

// ---------------------------------------------------------------------------
// Notifications
// ---------------------------------------------------------------------------

/// What happened, with the people it concerns before any filtering.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Event {
    /// A message or a document mentions these targets (users, groups, linked objects).
    Mention { targets: Vec<Uuid> },
    /// A comment or thread reply: the creator of what is commented on and the authors of
    /// the earlier messages there; those mentioned in the same message hear of the
    /// mention instead.
    Reply {
        creator: Uuid,
        earlier_authors: Vec<Uuid>,
        mentioned: Vec<Uuid>,
    },
    /// A ticket was assigned.
    Assignment { assignee: Option<Uuid> },
    /// A ticket changed its state.
    StateChange {
        creator: Uuid,
        assignee: Option<Uuid>,
    },
}

/// Who exists and who may read the object the notification is about.
#[derive(Debug, Clone, Default)]
pub struct People {
    /// Active users.
    pub users: HashSet<Uuid>,
    /// Groups and their members.
    pub groups: HashMap<Uuid, Vec<Uuid>>,
    /// The users who can read the object.
    pub readers: HashSet<Uuid>,
}

impl People {
    /// The people behind a list of mentioned ids: users as they are, groups as their
    /// members; ids of other objects are dropped.
    pub fn expand(&self, targets: &[Uuid]) -> Vec<Uuid> {
        let mut out = Vec::new();
        for t in targets {
            let found: Vec<Uuid> = match self.groups.get(t) {
                Some(members) => members.clone(),
                None => vec![*t],
            };
            for id in found {
                if self.users.contains(&id) && !out.contains(&id) {
                    out.push(id);
                }
            }
        }
        out
    }
}

/// The recipients of a notification, each once: never the actor, never a group as such,
/// never someone who does not exist any more or cannot read the object.
pub fn recipients(event: &Event, actor: Uuid, people: &People) -> Vec<Uuid> {
    let candidates: Vec<Uuid> = match event {
        Event::Mention { targets } => people.expand(targets),
        Event::Reply {
            creator,
            earlier_authors,
            mentioned,
        } => {
            let mentioned = people.expand(mentioned);
            std::iter::once(*creator)
                .chain(earlier_authors.iter().copied())
                .filter(|id| !mentioned.contains(id))
                .collect()
        }
        Event::Assignment { assignee } => assignee.iter().copied().collect(),
        Event::StateChange { creator, assignee } => {
            std::iter::once(*creator).chain(*assignee).collect()
        }
    };
    let mut out = Vec::new();
    for id in candidates {
        if id != actor
            && people.users.contains(&id)
            && people.readers.contains(&id)
            && !out.contains(&id)
        {
            out.push(id);
        }
    }
    out
}

#[cfg(test)]
#[path = "policy_tests.rs"]
mod tests;
