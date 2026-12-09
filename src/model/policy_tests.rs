//! Unit tests of `policy`.

use super::*;
use serde_json::json;

fn id(n: u128) -> Uuid {
    Uuid::from_u128(n)
}

#[test]
fn share_levels_bits_and_controls_in_one_table() {
    // (mask, level shown, label, edit, comment, schema, share)
    let table = [
        (0, VIEW, "Can view", false, false, false, false),
        (1, VIEW, "Can view", false, false, false, false),
        (3, COMMENT, "Can comment", false, true, false, false),
        (7, EDIT, "Can edit", true, true, false, false),
        (15, FULL, "Full access", true, true, true, true),
        // Masks that are no level are shown as the level of their highest bit, and
        // enable exactly what their bits say.
        (2, COMMENT, "Can comment", false, true, false, false),
        (4, EDIT, "Can edit", true, false, false, false),
        (5, EDIT, "Can edit", true, false, false, false),
        (6, EDIT, "Can edit", true, true, false, false),
        (8, FULL, "Full access", false, false, true, true),
        (9, FULL, "Full access", false, false, true, true),
        (11, FULL, "Full access", false, true, true, true),
        (13, FULL, "Full access", true, false, true, true),
        // Bits beyond the four mean nothing.
        (16, VIEW, "Can view", false, false, false, false),
        (16 + 7, EDIT, "Can edit", true, true, false, false),
        (-1, FULL, "Full access", true, true, true, true),
    ];
    for (mask, level, label, edit, comment, schema, share) in table {
        assert_eq!(level_of(mask), level, "{mask}");
        assert_eq!(level_label(mask), label, "{mask}");
        assert_eq!(
            controls(mask),
            Controls {
                edit,
                comment,
                schema,
                share
            },
            "{mask}"
        );
    }
    // Level to bits and back: each level is itself as a mask and includes the ones below.
    assert_eq!(LEVELS, [1, 3, 7, 15]);
    for (i, level) in LEVELS.iter().enumerate() {
        assert_eq!(grant_mask(*level), Some(*level));
        assert_eq!(level_of(*level), *level);
        assert!(can_read(*level));
        for lower in &LEVELS[..i] {
            assert_eq!(level & lower, *lower);
        }
    }
    assert_eq!(
        (
            READ | COMMENT_BIT | WRITE | ADMIN,
            READ,
            COMMENT_BIT,
            WRITE,
            ADMIN
        ),
        (FULL, 1, 2, 4, 8)
    );
    // Removing an entry is level 0; nothing else is a level.
    assert_eq!(grant_mask(0), Some(0));
    for not_a_level in [2, 4, 5, 6, 8, 9, 14, 16, 31, -1, i32::MAX, i32::MIN] {
        assert_eq!(grant_mask(not_a_level), None, "{not_a_level}");
    }
    assert!(!can_read(0) && !can_read(6) && can_read(9));
}

fn space(n: u128, container: Option<u128>) -> SpaceInfo {
    SpaceInfo {
        id: id(n),
        container: container.map(id),
        readable: true,
        deleted: false,
        core_ref: None,
    }
}

#[test]
fn navigable_spaces_over_a_small_tree() {
    // home(1) ─ team(2) ─ sub(3)
    //         ├ trash(4, deleted) ─ in trash(5)
    //         └ secret(6, not readable) ─ shared below(7)
    // directory(10) ─ inside(11);  direct(20) ─ dm(21);  loose(30, parent unknown)
    let tree = vec![
        SpaceInfo {
            core_ref: Some("home".into()),
            ..space(1, None)
        },
        space(2, Some(1)),
        space(3, Some(2)),
        SpaceInfo {
            deleted: true,
            ..space(4, Some(1))
        },
        space(5, Some(4)),
        SpaceInfo {
            readable: false,
            ..space(6, Some(1))
        },
        space(7, Some(6)),
        SpaceInfo {
            core_ref: Some("directory".into()),
            ..space(10, None)
        },
        space(11, Some(10)),
        SpaceInfo {
            core_ref: Some("direct".into()),
            ..space(20, None)
        },
        space(21, Some(20)),
        space(30, Some(99)),
    ];
    assert_eq!(navigable(&tree), vec![id(1), id(2), id(3), id(7), id(30)]);

    // One at a time: what makes a space not navigable.
    let cases = [
        ("an ordinary space", space(1, None), true),
        (
            "the home space",
            SpaceInfo {
                core_ref: Some("home".into()),
                ..space(1, None)
            },
            true,
        ),
        (
            "not readable",
            SpaceInfo {
                readable: false,
                ..space(1, None)
            },
            false,
        ),
        (
            "deleted",
            SpaceInfo {
                deleted: true,
                ..space(1, None)
            },
            false,
        ),
        (
            "the directory",
            SpaceInfo {
                core_ref: Some("directory".into()),
                ..space(1, None)
            },
            false,
        ),
        (
            "the direct-message space",
            SpaceInfo {
                core_ref: Some("direct".into()),
                ..space(1, None)
            },
            false,
        ),
        (
            "another system space",
            SpaceInfo {
                core_ref: Some("archive".into()),
                ..space(1, None)
            },
            true,
        ),
        (
            "a name that only resembles one",
            SpaceInfo {
                core_ref: Some("Directory".into()),
                ..space(1, None)
            },
            true,
        ),
    ];
    for (what, s, want) in cases {
        assert_eq!(
            navigable(std::slice::from_ref(&s)) == vec![s.id],
            want,
            "{what}"
        );
    }

    // The rule does not ask who is asking: the master's list (everything readable) hides
    // the same two system spaces.
    let master: Vec<SpaceInfo> = tree
        .iter()
        .cloned()
        .map(|s| SpaceInfo {
            readable: true,
            ..s
        })
        .collect();
    assert_eq!(
        navigable(&master),
        vec![id(1), id(2), id(3), id(6), id(7), id(30)]
    );
    // Deep below a hidden space is hidden too; the order of the input is kept.
    let deep = vec![
        space(3, Some(2)),
        space(2, Some(1)),
        SpaceInfo {
            core_ref: Some("direct".into()),
            ..space(1, None)
        },
        space(9, None),
        space(8, Some(9)),
    ];
    assert_eq!(navigable(&deep), vec![id(9), id(8)]);
    // A cycle, which the database forbids, hides its members instead of hanging.
    assert_eq!(
        navigable(&[space(1, Some(2)), space(2, Some(1)), space(3, None)]),
        vec![id(3)]
    );
    assert_eq!(navigable(&[space(1, Some(1))]), Vec::<Uuid>::new());
    assert_eq!(navigable(&[]), Vec::<Uuid>::new());
}

fn stored() -> Vec<StoredState> {
    vec![
        StoredState {
            id: 1,
            name: "open".into(),
            in_use: 4,
        },
        StoredState {
            id: 2,
            name: "doing".into(),
            in_use: 0,
        },
        StoredState {
            id: 3,
            name: "done".into(),
            in_use: 1,
        },
    ]
}

fn valid() -> Value {
    json!({
        "id": 5, "name": " Tickets ",
        "states": [
            {"id": 1, "name": "open", "category": "open", "initial": true},
            {"id": 3, "name": "done", "category": "done", "initial": false},
            {"name": " blocked ", "category": "active", "initial": false},
        ],
        "transitions": [
            {"from": "open", "to": "done", "right": 4},
            {"from": "done", "to": "open"},
            {"from": "open", "to": "blocked", "right": "8"},
            {"from": "open", "to": "done", "right": 1},
        ],
    })
}

/// `valid()` with one thing changed.
fn with(path: &str, value: Value) -> Value {
    let mut v = valid();
    *v.pointer_mut(path).unwrap_or_else(|| panic!("{path}")) = value;
    v
}

#[test]
fn a_valid_workflow_definition_is_read_in_order() {
    let d = check_definition(&valid(), &stored()).unwrap();
    assert_eq!((d.id, d.name.as_str()), (Some(5), "Tickets"));
    // State order is the order given, from 1; ids are kept, new states have none; the
    // unused state "doing" was left out and goes.
    assert_eq!(
        d.states,
        vec![
            StateDef {
                id: Some(1),
                name: "open".into(),
                category: "open".into(),
                initial: true,
                position: 1
            },
            StateDef {
                id: Some(3),
                name: "done".into(),
                category: "done".into(),
                initial: false,
                position: 2
            },
            StateDef {
                id: None,
                name: "blocked".into(),
                category: "active".into(),
                initial: false,
                position: 3
            },
        ]
    );
    // A transition needs "write" unless it says otherwise; a pair given twice counts once.
    assert_eq!(
        d.transitions,
        vec![
            TransitionDef {
                from: "open".into(),
                to: "done".into(),
                right: 4
            },
            TransitionDef {
                from: "done".into(),
                to: "open".into(),
                right: 4
            },
            TransitionDef {
                from: "open".into(),
                to: "blocked".into(),
                right: 8
            },
        ]
    );
    // A new workflow: no id, no stored states, no transitions.
    let new = json!({"name": "Simple", "states": [{"name": "only", "category": "open", "initial": true}]});
    let d = check_definition(&new, &[]).unwrap();
    assert_eq!((d.id, d.states.len(), d.transitions.len()), (None, 1, 0));
    assert!(check_definition(&with("/transitions", json!(null)), &stored()).is_ok());
    assert!(check_definition(&with("/id", json!("5")), &stored()).is_ok());
    // Reordering is just another order.
    let mut reordered = valid();
    reordered["states"].as_array_mut().unwrap().reverse();
    let d = check_definition(&reordered, &stored()).unwrap();
    assert_eq!(
        d.states
            .iter()
            .map(|s| (s.name.as_str(), s.position))
            .collect::<Vec<_>>(),
        vec![("blocked", 1), ("done", 2), ("open", 3)]
    );
}

#[test]
fn an_invalid_workflow_definition_is_refused_with_the_reason() {
    let cases: Vec<(&str, Value, &str)> = vec![
        (
            "no name",
            with("/name", json!("  ")),
            "a workflow needs a name",
        ),
        (
            "a name that is no text",
            with("/name", json!(7)),
            "a workflow needs a name",
        ),
        (
            "no states",
            with("/states", json!([])),
            "a workflow needs at least one state",
        ),
        (
            "states that are no list",
            with("/states", json!({"name": "x"})),
            "a workflow needs at least one state",
        ),
        // Exactly one initial state.
        (
            "no initial state",
            with("/states/0/initial", json!(false)),
            "exactly one state must be the initial one",
        ),
        (
            "two initial states",
            with("/states/1/initial", json!(true)),
            "exactly one state must be the initial one",
        ),
        (
            "initial that is no boolean",
            with("/states/0/initial", json!("true")),
            "exactly one state must be the initial one",
        ),
        // Names.
        (
            "a state without a name",
            with("/states/2/name", json!("")),
            "every state needs a name",
        ),
        (
            "a blank state name",
            with("/states/2/name", json!("   ")),
            "every state needs a name",
        ),
        (
            "two states of one name",
            with("/states/2/name", json!("open")),
            "state names must be different",
        ),
        (
            "the same name but for spaces",
            with("/states/2/name", json!(" done ")),
            "state names must be different",
        ),
        (
            "an unknown category",
            with("/states/2/category", json!("waiting")),
            "the category of a state is open, active or done",
        ),
        (
            "no category",
            with("/states/2/category", json!(null)),
            "the category of a state is open, active or done",
        ),
        // State ids are those of this workflow, each once.
        (
            "a state id of another workflow",
            with("/states/1/id", json!(99)),
            "unknown state id",
        ),
        (
            "the same state id twice",
            with("/states/1/id", json!(1)),
            "unknown state id",
        ),
        (
            "a state id that is no number",
            with("/states/1/id", json!("x")),
            "unknown state id",
        ),
        (
            "a state id that is a list",
            with("/states/1/id", json!([3])),
            "unknown state id",
        ),
        // Transitions run between two different states of the definition.
        (
            "a transition from an unknown state",
            with("/transitions/0/from", json!("nowhere")),
            "a transition needs two different, known states",
        ),
        (
            "a transition to an unknown state",
            with("/transitions/0/to", json!("doing")),
            "a transition needs two different, known states",
        ),
        (
            "a transition to itself",
            with("/transitions/0/to", json!("open")),
            "a transition needs two different, known states",
        ),
        (
            "a transition without states",
            with("/transitions/0", json!({})),
            "a transition needs two different, known states",
        ),
        (
            "transitions that are no list",
            with("/transitions", json!("open>done")),
            "a transition needs two different, known states",
        ),
        (
            "a right that is no single right",
            with("/transitions/0/right", json!(3)),
            "the right of a transition is read, comment, write or admin",
        ),
        (
            "a right of nothing",
            with("/transitions/0/right", json!(0)),
            "the right of a transition is read, comment, write or admin",
        ),
        (
            "a right that is no number",
            with("/transitions/0/right", json!("write")),
            "the right of a transition is read, comment, write or admin",
        ),
        (
            "a workflow id that is none",
            with("/id", json!("five")),
            "no such workflow",
        ),
    ];
    for (what, def, want) in cases {
        assert_eq!(
            check_definition(&def, &stored()),
            Err(want.to_string()),
            "{what}"
        );
    }
    // Removing a state that objects are in is refused, by name and count; an unused one
    // may go.
    let without = |keep: &[i64]| {
        let mut v = valid();
        v["states"]
            .as_array_mut()
            .unwrap()
            .retain(|s| s["id"].as_i64().is_none_or(|i| keep.contains(&i)));
        v["transitions"] = json!([]);
        v
    };
    assert_eq!(
        check_definition(&without(&[1]), &stored()),
        Err("the state \"done\" is in use by 1 object(s) and cannot be removed".to_string())
    );
    let mut no_open = without(&[3]);
    no_open["states"][0]["initial"] = json!(true);
    assert_eq!(
        check_definition(&no_open, &stored()),
        Err("the state \"open\" is in use by 4 object(s) and cannot be removed".to_string())
    );
    assert!(check_definition(&without(&[1, 3]), &stored()).is_ok());
    // Renaming a state in use is not removing it.
    assert!(
        check_definition(&with("/states/1/name", json!("closed")), &stored()).is_err(),
        "its transitions still say done"
    );
    let mut renamed = with("/states/1/name", json!("closed"));
    renamed["transitions"] = json!([{"from": "open", "to": "closed"}]);
    assert!(check_definition(&renamed, &stored()).is_ok());
    // What the database says is what the user reads.
    assert_eq!(
        crate::db::presentable("exactly one state must be the initial one"),
        "Exactly one state must be the initial one"
    );
}

#[test]
fn the_states_an_object_can_be_moved_to() {
    // open(1) → doing(2) with write; doing → done(3) with write; done → open with admin;
    // open → done with comment.
    let steps = [
        Step {
            from: 1,
            to: 2,
            right: WRITE,
        },
        Step {
            from: 2,
            to: 3,
            right: WRITE,
        },
        Step {
            from: 3,
            to: 1,
            right: ADMIN,
        },
        Step {
            from: 1,
            to: 3,
            right: COMMENT_BIT,
        },
    ];
    let order = [1, 2, 3];
    let cases = [
        // (state, rights, targets)
        (Some(1), FULL, vec![2, 3]),
        (Some(1), EDIT, vec![2, 3]),
        (Some(1), COMMENT, vec![3]),
        (Some(1), VIEW, vec![]),
        (Some(2), EDIT, vec![3]),
        (Some(2), COMMENT, vec![]),
        (Some(3), EDIT, vec![]),
        (Some(3), FULL, vec![1]),
        (Some(3), 0, vec![]),
        // A state the workflow does not know, or no state at all: nowhere to go.
        (Some(9), FULL, vec![]),
        (None, FULL, vec![]),
    ];
    for (state, rights, want) in cases {
        assert_eq!(
            allowed_targets(&steps, &order, state, rights),
            want,
            "{state:?} with {rights}"
        );
    }
    // The answer follows the order of the workflow's states, not that of the transitions.
    assert_eq!(
        allowed_targets(&steps, &[3, 2, 1], Some(1), FULL),
        vec![3, 2]
    );
    // A state missing from the order is not offered; a transition to the state itself
    // is no move; without transitions nothing moves.
    assert_eq!(allowed_targets(&steps, &[1, 3], Some(1), FULL), vec![3]);
    assert_eq!(
        allowed_targets(
            &[Step {
                from: 1,
                to: 1,
                right: READ
            }],
            &order,
            Some(1),
            FULL
        ),
        Vec::<i32>::new()
    );
    assert_eq!(
        allowed_targets(&[], &order, Some(1), FULL),
        Vec::<i32>::new()
    );
    // Two transitions for one pair: either right is enough.
    let either = [
        Step {
            from: 1,
            to: 2,
            right: ADMIN,
        },
        Step {
            from: 1,
            to: 2,
            right: COMMENT_BIT,
        },
    ];
    assert_eq!(allowed_targets(&either, &order, Some(1), COMMENT), vec![2]);
}

/// ada(1), bob(2), cy(3), dee(4, cannot read), eve(5, deactivated); the group design(10)
/// holds ada, bob, dee and eve; ops(11) holds cy; a document(20).
fn people() -> People {
    People {
        users: [1, 2, 3, 4].map(id).into(),
        groups: HashMap::from([
            (id(10), [1, 2, 4, 5].map(id).to_vec()),
            (id(11), vec![id(3)]),
            (id(12), vec![]),
        ]),
        readers: [1, 2, 3, 5].map(id).into(),
    }
}

#[test]
fn who_is_notified() {
    let p = people();
    let ids = |list: &[u128]| list.iter().map(|n| id(*n)).collect::<Vec<Uuid>>();
    let cases: Vec<(&str, Event, u128, Vec<u128>)> = vec![
        // Mentions.
        (
            "a person",
            Event::Mention { targets: ids(&[2]) },
            1,
            vec![2],
        ),
        (
            "several, each once, in order",
            Event::Mention {
                targets: ids(&[3, 2, 3]),
            },
            1,
            vec![3, 2],
        ),
        (
            "never the actor",
            Event::Mention {
                targets: ids(&[1, 2]),
            },
            1,
            vec![2],
        ),
        (
            "only the actor",
            Event::Mention { targets: ids(&[1]) },
            1,
            vec![],
        ),
        (
            "a group is its members, without the actor, the unreadable and the gone",
            Event::Mention {
                targets: ids(&[10]),
            },
            1,
            vec![2],
        ),
        (
            "a group and one of its members",
            Event::Mention {
                targets: ids(&[10, 2, 11]),
            },
            9,
            vec![1, 2, 3],
        ),
        (
            "an empty group",
            Event::Mention {
                targets: ids(&[12]),
            },
            1,
            vec![],
        ),
        (
            "someone without read access",
            Event::Mention { targets: ids(&[4]) },
            1,
            vec![],
        ),
        (
            "someone deactivated",
            Event::Mention { targets: ids(&[5]) },
            1,
            vec![],
        ),
        (
            "a linked page is nobody",
            Event::Mention {
                targets: ids(&[20, 2]),
            },
            1,
            vec![2],
        ),
        (
            "nothing mentioned",
            Event::Mention { targets: vec![] },
            1,
            vec![],
        ),
        // Replies: the creator of what is commented on and the earlier authors.
        (
            "the creator and the others in the thread",
            Event::Reply {
                creator: id(1),
                earlier_authors: ids(&[2, 3, 2]),
                mentioned: vec![],
            },
            3,
            vec![1, 2],
        ),
        (
            "the actor's own thread",
            Event::Reply {
                creator: id(1),
                earlier_authors: ids(&[1]),
                mentioned: vec![],
            },
            1,
            vec![],
        ),
        (
            "those mentioned hear of the mention, not of the reply",
            Event::Reply {
                creator: id(1),
                earlier_authors: ids(&[2, 3]),
                mentioned: ids(&[2]),
            },
            9,
            vec![1, 3],
        ),
        (
            "mentioned through a group",
            Event::Reply {
                creator: id(3),
                earlier_authors: ids(&[1, 2]),
                mentioned: ids(&[10]),
            },
            9,
            vec![3],
        ),
        (
            "an author who lost access",
            Event::Reply {
                creator: id(4),
                earlier_authors: ids(&[2]),
                mentioned: vec![],
            },
            1,
            vec![2],
        ),
        // Assignment.
        (
            "the assignee",
            Event::Assignment {
                assignee: Some(id(2)),
            },
            1,
            vec![2],
        ),
        (
            "assigning oneself",
            Event::Assignment {
                assignee: Some(id(1)),
            },
            1,
            vec![],
        ),
        (
            "nobody assigned",
            Event::Assignment { assignee: None },
            1,
            vec![],
        ),
        (
            "an assignee who cannot read the ticket",
            Event::Assignment {
                assignee: Some(id(4)),
            },
            1,
            vec![],
        ),
        (
            "a group is not assigned",
            Event::Assignment {
                assignee: Some(id(10)),
            },
            1,
            vec![],
        ),
        // State change: the creator and the assignee.
        (
            "creator and assignee",
            Event::StateChange {
                creator: id(1),
                assignee: Some(id(2)),
            },
            3,
            vec![1, 2],
        ),
        (
            "the creator moves it",
            Event::StateChange {
                creator: id(1),
                assignee: Some(id(2)),
            },
            1,
            vec![2],
        ),
        (
            "the assignee moves it",
            Event::StateChange {
                creator: id(1),
                assignee: Some(id(2)),
            },
            2,
            vec![1],
        ),
        (
            "creator is the assignee",
            Event::StateChange {
                creator: id(2),
                assignee: Some(id(2)),
            },
            1,
            vec![2],
        ),
        (
            "unassigned",
            Event::StateChange {
                creator: id(1),
                assignee: None,
            },
            3,
            vec![1],
        ),
        (
            "unassigned and moved by its creator",
            Event::StateChange {
                creator: id(1),
                assignee: None,
            },
            1,
            vec![],
        ),
    ];
    for (what, event, actor, want) in cases {
        assert_eq!(recipients(&event, id(actor), &p), ids(&want), "{what}");
    }
    // Groups expand to their active members; other ids are dropped.
    assert_eq!(p.expand(&ids(&[10, 3, 20, 1])), ids(&[1, 2, 4, 3]));
    assert!(People::default().expand(&ids(&[1])).is_empty());
}
