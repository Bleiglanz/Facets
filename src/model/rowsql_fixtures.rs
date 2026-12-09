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
        target_table: None,
        target_primary: None,
        file: false,
        people: false,
        choices: vec![],
        primary: id == 1,
    }
}

pub(crate) fn relation(id: i32, table: &str, primary: Option<&str>) -> Column {
    Column {
        target_facet: Some(90 + id),
        target_table: Some(table.into()),
        target_primary: primary.map(str::to_string),
        ..col(id, "relation")
    }
}

/// 1 text (primary), 2 integer, 3 numeric, 4 boolean, 5 date, 6 timestamp, 7 rich text,
/// 8 relation to a table, 9 file, 10 person, 11 text limited to choices.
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
            relation(8, "row_2", Some("c_20")),
            Column {
                file: true,
                ..relation(9, "file", Some("name"))
            },
            Column {
                people: true,
                ..relation(10, "principal", Some("name"))
            },
            Column {
                choices: vec!["low".into(), "high".into()],
                ..col(11, "text")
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
    for c in &t.columns {
        names.push(c.pg_name.clone());
        names.extend(c.target_table.clone());
        names.extend(c.target_primary.clone());
    }
    names
}
