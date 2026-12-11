//! Test fixtures of `rowsql`.

use super::*;

pub(crate) const UUID_A: &str = "018f0000-0000-7000-8000-00000000000a";

pub(crate) fn col(id: i32, kind: &str) -> Column {
    Column {
        id,
        name: format!("C{id}"),
        pg_name: format!("c_{id}"),
        kind: kind.into(),
        target: None,
        target_name: None,
        target_facet: None,
        multi: false,
        file: false,
        people: false,
        choices: vec![],
        primary: id == 1,
    }
}

/// A relation to the rows of another table, holding one target.
pub(crate) fn relation(id: i32) -> Column {
    Column {
        target_facet: Some(90 + id),
        ..col(id, "relation")
    }
}

pub(crate) fn choice(id: i32, label: &str, color: &str) -> Choice {
    Choice {
        id,
        label: label.into(),
        color: color.into(),
    }
}

/// 1 text (the title), 2 integer, 3 numeric, 4 boolean, 5 date, 6 timestamp, 7 rich text,
/// 8 relation to a table (one target), 9 files, 10 person, 11 choice (options 31 "low",
/// 32 "high", in this order), 12 relation to a table (several targets).
pub(crate) fn table() -> Table {
    Table {
        id: Uuid::nil(),
        name: "T".into(),
        container_id: None,
        facet_id: 1,
        pg_table: "row_1".into(),
        rights: 7,
        columns: vec![
            col(1, "text"),
            col(2, "integer"),
            col(3, "numeric"),
            col(4, "boolean"),
            col(5, "date"),
            col(6, "timestamp"),
            col(7, "richtext"),
            relation(8),
            Column {
                file: true,
                multi: true,
                target_facet: Some(99),
                ..col(9, "file")
            },
            Column {
                people: true,
                ..relation(10)
            },
            Column {
                choices: vec![choice(31, "low", "gray"), choice(32, "high", "red")],
                ..col(11, "choice")
            },
            Column {
                multi: true,
                ..relation(12)
            },
        ],
        scope: None,
    }
}

/// The same columns as the tickets of a space.
pub(crate) fn tickets() -> Table {
    Table {
        scope: Some(UUID_A.parse().unwrap()),
        pg_table: "ticket".into(),
        ..table()
    }
}

pub(crate) fn filter(col: Key, op: &str, value: Option<Value>, value2: Option<Value>) -> Filter {
    Filter {
        col,
        op: op.into(),
        value,
        value2,
        label: None,
    }
}

/// Every double-quoted identifier of an SQL text.
pub(crate) fn identifiers(sql: &str) -> Vec<String> {
    sql.split('"')
        .skip(1)
        .step_by(2)
        .map(str::to_string)
        .collect()
}

pub(crate) fn valid_identifier(name: &str) -> bool {
    let mut chars = name.chars();
    matches!(chars.next(), Some('a'..='z' | '_'))
        && chars.all(|c| matches!(c, 'a'..='z' | '0'..='9' | '_'))
}

pub(crate) fn catalog_names(t: &Table) -> Vec<String> {
    let mut names = vec![t.pg_table.clone()];
    // Relation and file columns have no physical column: their names never appear.
    for c in t.columns.iter().filter(|c| !c.is_list()) {
        names.push(c.pg_name.clone());
    }
    names
}
