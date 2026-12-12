//! Unit tests of `viewspec`.

use super::*;
use crate::model::rowsql::fixtures::*;
use crate::model::rowsql::{Column, RowData, ops_of};
use proptest::prelude::*;
use uuid::Uuid;

fn err_on(t: &Table, v: Value) -> String {
    match validate(t, &v) {
        Err(AppError::Rule(m)) => m,
        other => panic!("expected a refusal of {v}, got {other:?}"),
    }
}

fn err(v: Value) -> String {
    err_on(&table(), v)
}

fn spec(v: Value) -> Spec {
    validate(&table(), &v).unwrap_or_else(|e| panic!("{v}: {e:?}"))
}

/// The aggregate of a chart's query, without what numbers its series.
fn inner(text: &str) -> &str {
    text.strip_prefix(CHART_HEAD)
        .and_then(|t| t.strip_suffix(CHART_TAIL))
        .unwrap_or_else(|| panic!("no chart query: {text}"))
}

fn chart(v: Value) -> ChartSql {
    chart_sql(&table(), &spec(json!({ "chart": v })))
        .unwrap()
        .unwrap()
}

const FROM: &str = "from \"row_1\" r join object o on o.id = r.object_id left join workflow_state ws on ws.workflow_id = o.workflow_id and ws.id = o.state_id where o.deleted_at is null";

/// A value that fits the kind, as JSON.
fn sample(kind: &str) -> Value {
    match kind {
        "integer" => json!(5),
        "numeric" => json!(1.5),
        "boolean" => json!(true),
        "date" => json!("2026-02-28"),
        "timestamp" => json!("2026-02-28T10:00:00Z"),
        "person" => json!(UUID_A),
        "relation" | "file" | "tags" => json!([UUID_A]),
        "choice" => json!(31),
        _ => json!("open"),
    }
}

fn keys() -> Vec<(Value, &'static str)> {
    vec![
        (json!(1), "text"),
        (json!(2), "integer"),
        (json!(3), "numeric"),
        (json!(4), "boolean"),
        (json!(5), "date"),
        (json!(6), "timestamp"),
        (json!(7), "richtext"),
        (json!(8), "relation"),
        (json!(9), "file"),
        (json!(11), "choice"),
        (json!(12), "relation"),
        (json!("state"), "state"),
        (json!("created_at"), "timestamp"),
        (json!("created_by"), "person"),
        (json!("tags"), "tags"),
    ]
}

const ALL_OPS: [&str; 15] = [
    "has_any",
    "has_all",
    "has_none",
    "contains",
    "equals",
    "empty",
    "=",
    "<",
    ">",
    "between",
    "is",
    "is_not",
    "is_empty",
    "contains_any",
    "contains_all",
];

#[test]
fn tags_are_filtered_by_any_all_and_none_of_a_list() {
    const UUID_B: &str = "0190a0b0-0000-7000-8000-00000000000b";
    let t = table();
    let where_of = |op: &str, value: Value| {
        let s = spec(json!({"filters": [{"column": "tags", "op": op, "value": value}]}));
        where_sql(&t, &s.query()).unwrap()
    };
    // The live tags of the row among those named; the list is one bound value.
    const HIT: &str = "from edge te join tag tg on tg.object_id = te.dst
    where te.src = r.object_id and te.kind = 'tag' and tg.live and te.dst = any ($1::uuid[])";
    let (sql, params) = where_of("has_any", json!([UUID_A, UUID_B]));
    assert_eq!(
        sql,
        format!("o.deleted_at is null and exists (select 1 {HIT})")
    );
    assert_eq!(params, vec![Some(format!("{{{UUID_A},{UUID_B}}}"))]);
    let (sql, _) = where_of("has_none", json!([UUID_A]));
    assert_eq!(
        sql,
        format!("o.deleted_at is null and not exists (select 1 {HIT})")
    );
    let (sql, params) = where_of("has_all", json!([UUID_A, UUID_B, UUID_A]));
    assert_eq!(
        sql,
        format!("o.deleted_at is null and (select count(*) {HIT}) = cardinality($1::uuid[])")
    );
    // Named twice counts once, or "all of" could never hold.
    assert_eq!(params, vec![Some(format!("{{{UUID_A},{UUID_B}}}"))]);
    // One id is a list of one; no value is the empty list (nothing has any of nothing).
    let (_, params) = where_of("has_any", json!(UUID_A));
    assert_eq!(params, vec![Some(format!("{{{UUID_A}}}"))]);
    let (_, params) = where_of("has_any", json!(null));
    assert_eq!(params, vec![Some("{}".to_string())]);
    // The configuration reads back as it was written.
    let s = spec(
        json!({"filters": [{"column": "tags", "op": "has_all", "value": [UUID_A], "label": "urgent"}]}),
    );
    assert_eq!(
        s.to_json()["filters"],
        json!([{"column": "tags", "op": "has_all", "value": [UUID_A], "label": "urgent"}])
    );

    // Values that are not ids, and operators of other kinds.
    for value in [json!("urgent"), json!(["urgent"]), json!(7), json!(true)] {
        let m = err(json!({"filters": [{"column": "tags", "op": "has_any", "value": value}]}));
        assert!(
            m.contains("list of ids") || m.contains("does not fit"),
            "{value}: {m}"
        );
    }
    assert!(
        err(json!({"filters": [{"column": "tags", "op": "contains_any", "value": [UUID_A]}]}))
            .contains("is not an operator for tags")
    );
    // Tags are filtered by, and nothing else.
    assert!(err(json!({"sorts": [{"column": "tags"}]})).contains("not sorted by"));
    assert!(err(json!({"group_by": "tags"})).contains("group by"));
    assert!(err(json!({"columns": ["tags"]})).contains("a column of the source"));
    assert!(err(json!({"date": "tags"})).contains("a column of the source"));
    assert!(err(json!({"chart": {"type": "bar", "x": "tags"}})).contains("not charted by"));
    assert!(
        err(json!({"chart": {"type": "bar", "x": 1, "series": "tags"}})).contains("not charted by")
    );
    assert!(
        err(json!({"chart": {"type": "bar", "x": 1, "y": {"agg": "sum", "column": "tags"}}}))
            .contains("a column of the source")
    );
}

#[test]
fn every_operator_is_accepted_for_its_kinds_and_refused_for_the_others() {
    let t = table();
    let (mut accepted, mut refused) = (0, 0);
    for (column, kind) in keys() {
        for op in ALL_OPS {
            // A second value is a single one, also where the first is a list.
            let second = if matches!(kind, "relation" | "file" | "tags") {
                json!(null)
            } else {
                sample(kind)
            };
            let f = json!({"column": column, "op": op, "value": sample(kind), "value2": second});
            let raw = json!({ "filters": [f] });
            if ops_of(kind).contains(&op) {
                let s = validate(&t, &raw).unwrap_or_else(|e| panic!("{kind} {op}: {e:?}"));
                // What is accepted also compiles, with the value bound.
                let (sql, params) = where_sql(&t, &s.query()).unwrap();
                assert!(sql.starts_with("o.deleted_at is null and "), "{sql}");
                assert!(!sql.contains("open") && !sql.contains("2026") && !sql.contains(UUID_A));
                assert_eq!(
                    params.is_empty(),
                    op == "empty" || op == "is_empty",
                    "{kind} {op}"
                );
                accepted += 1;
            } else {
                let m = err(raw);
                assert!(m.contains("is not an operator for"), "{kind} {op}: {m}");
                refused += 1;
            }
        }
    }
    assert_eq!((accepted, refused), (45, 180));
    // Operators that do not exist, and a missing one.
    for op in [
        json!("like"),
        json!("; delete from object"),
        json!(""),
        json!(null),
        json!(7),
    ] {
        assert!(
            err(json!({"filters": [{"column": 1, "op": op, "value": "x"}]}))
                .contains("not an operator")
        );
    }
}

#[test]
fn filter_values_must_fit_the_kind() {
    for (column, value) in [
        (json!(2), json!("abc")),
        (json!(2), json!(1.5)),
        (json!(3), json!("1,5")),
        (json!(5), json!(20260228)),
        (json!(4), json!("yes")),
        (json!(8), json!("not-a-uuid")),
        (json!(12), json!(7)),
        (json!(11), json!("low")),
        (json!("created_by"), json!("me")),
    ] {
        let op = if column == json!(8) || column == json!(12) {
            "contains_any"
        } else if column == json!(4) || column == json!(11) || column == json!("created_by") {
            "is"
        } else {
            "="
        };
        let m = err(json!({"filters": [{"column": column, "op": op, "value": value}]}));
        assert!(m.contains("does not fit"), "{column} {value}: {m}");
    }
    for value in [json!({"a": 1}), json!([1, 2])] {
        assert!(
            err(json!({"filters": [{"column": 1, "op": "equals", "value": value}]}))
                .contains("must be text")
        );
        assert!(
            err(json!({"filters": [{"column": 2, "op": "between", "value": 1, "value2": value}]}))
                .contains("must be text")
        );
    }
    assert!(
        err(json!({"filters": [{"column": 2, "op": "between", "value": 1}]}))
            .contains("two values")
    );
    assert!(
        err(json!({"filters": [{"column": 2, "op": "between", "value2": 1}]}))
            .contains("two values")
    );
    // The label of a relation filter is a short text.
    let s = spec(
        json!({"filters": [{"column": 8, "op": "contains_any", "value": UUID_A, "label": "Acme"}]}),
    );
    assert_eq!(s.filters[0].label.as_deref(), Some("Acme"));
    assert!(
        err(json!({"filters": [{"column": 8, "op": "is_empty", "label": "x".repeat(201)}]}))
            .contains("label")
    );
    assert!(
        err(json!({"filters": [{"column": 8, "op": "is_empty", "label": 5}]})).contains("label")
    );
}

#[test]
fn unknown_foreign_and_dropped_columns_are_refused_everywhere() {
    // 99 was never a column, 20 is a column of the other table, 3 is dropped below.
    let mut t = table();
    t.columns.retain(|c| c.id != 3);
    for id in [
        json!(99),
        json!(20),
        json!(3),
        json!(-1),
        json!("c_1"),
        json!("name; drop table x"),
        json!(null),
        json!(1.5),
        json!([1]),
    ] {
        let places = [
            json!({"filters": [{"column": id, "op": "equals", "value": "x"}]}),
            json!({"sorts": [{"column": id}]}),
            json!({"columns": [id]}),
            json!({"chart": {"type": "bar", "x": 1, "y": {"agg": "sum", "column": id}}}),
            json!({"chart": {"type": "bar", "x": 1, "series": id}}),
        ];
        for raw in places {
            // A missing series or column is "none", which is allowed.
            if id.is_null() && (raw.get("chart").is_some()) {
                continue;
            }
            let m = err_on(&t, raw.clone());
            assert!(
                m.contains("does not belong")
                    || m.contains("unknown column")
                    || m.contains("needs a column"),
                "{raw}: {m}"
            );
        }
        if !id.is_null() {
            for raw in [
                json!({"group_by": id}),
                json!({"date": id}),
                json!({"chart": {"type": "bar", "x": id}}),
            ] {
                let m = err_on(&t, raw.clone());
                assert!(
                    m.contains("does not belong") || m.contains("unknown column"),
                    "{raw}: {m}"
                );
            }
        }
    }
    assert!(err(json!({"columns": [1, "state"]})).contains("a column of the source"));
}

#[test]
fn pseudo_columns_filter_and_sort_and_only_the_state_groups() {
    let s = spec(json!({
        "filters": [{"column": "state", "op": "is_not", "value": "done"},
                    {"column": "created_at", "op": "between", "value": "2026-01-01", "value2": "2026-02-01"},
                    {"column": "created_by", "op": "is", "value": UUID_A}],
        "sorts": [{"column": "state"}, {"column": "created_at", "dir": "desc"}, {"column": "created_by"}],
        "group_by": "state",
    }));
    assert_eq!(
        s.sorts,
        vec![
            (Key::State, true),
            (Key::CreatedAt, false),
            (Key::CreatedBy, true)
        ]
    );
    assert_eq!(s.group_by, Some(Key::State));
    let (sql, params) = where_sql(&table(), &s.query()).unwrap();
    assert_eq!(
        sql,
        "o.deleted_at is null and ws.name is distinct from $1 and o.created_at between $2::timestamptz and $3::timestamptz and o.created_by = $4::uuid"
    );
    assert_eq!(params.len(), 4);
    assert!(err(json!({"group_by": "created_at"})).contains("group by"));
    assert!(err(json!({"group_by": "created_by"})).contains("group by"));
    // In a chart they are x and series.
    let c = chart(json!({"type": "line", "x": "created_at", "series": "created_by"}));
    assert!(inner(&c.text).starts_with(
        "select to_char(o.created_at at time zone 'UTC', 'YYYY-MM-DD') as x, (select p.name from principal p where p.object_id = o.created_by) as s, count(*)::float8 as y, 1 as xo, 1 as so"
    ));
    let c = chart(json!({"type": "bar", "x": "state"}));
    assert!(inner(&c.text).starts_with("select ws.name as x, null::text as s, count(*)::float8 as y, min(ws.position) as xo, 1 as so"));
}

#[test]
fn sorts_take_several_keys_and_a_direction() {
    let s = spec(
        json!({"sorts": [{"column": 2, "dir": "desc"}, {"column": 1, "dir": "asc"}, {"column": "8"}]}),
    );
    assert_eq!(
        s.sorts,
        vec![
            (Key::Col(2), false),
            (Key::Col(1), true),
            (Key::Col(8), true)
        ]
    );
    assert!(err(json!({"sorts": [{"column": 1, "dir": "sideways"}]})).contains("direction"));
    assert!(err(json!({"sorts": [{"column": 1, "order": "asc"}]})).contains("unknown key"));
    assert!(err(json!({"sorts": [1]})).contains("must be an object"));
    assert!(err(json!({"sorts": {"column": 1}})).contains("must be a list"));
}

#[test]
fn grouping_is_by_state_text_checkbox_choice_or_single_relation() {
    for (g, k) in [
        (json!("state"), Key::State),
        (json!(1), Key::Col(1)),
        (json!(4), Key::Col(4)),
        (json!(8), Key::Col(8)),
        (json!(10), Key::Col(10)),
        (json!(11), Key::Col(11)),
    ] {
        assert_eq!(spec(json!({ "group_by": g })).group_by, Some(k));
    }
    // Numbers, dates, rich text and files do not group, and neither does a relation that
    // holds several targets: a card would stand in several columns.
    for g in [2, 3, 5, 6, 7, 9, 12] {
        assert!(err(json!({ "group_by": g })).contains("group by"), "{g}");
    }
    assert!(err(json!({ "group_by": "created_by" })).contains("group by"));
    assert_eq!(spec(json!({ "group_by": null })).group_by, None);
    assert_eq!(spec(json!({ "date": 5 })).date, Some(5));
    assert_eq!(spec(json!({ "date": 6 })).date, Some(6));
    assert!(err(json!({ "date": 1 })).contains("date column"));
    assert!(err(json!({ "date": "state" })).contains("a column of the source"));
}

fn row(cells: Value, relations: Value, meta: Value) -> RowData {
    RowData {
        id: Uuid::nil(),
        cells,
        relations,
        tags: json!([]),
        meta,
    }
}

fn keys_of(g: &[Group]) -> Vec<Option<&str>> {
    g.iter().map(|x| x.key.as_deref()).collect()
}

#[test]
fn the_columns_of_a_board_are_the_values_a_card_can_have() {
    let t = table();
    let state = |n: &str, c: &str| Group {
        key: Some(n.into()),
        label: n.into(),
        category: Some(c.into()),
        color: None,
    };
    // States: those of the workflow in order, then states of an earlier workflow that
    // rows still hold.
    let rows = vec![
        row(
            json!({}),
            json!({}),
            json!({"state": "open", "category": "open"}),
        ),
        row(
            json!({}),
            json!({}),
            json!({"state": "legacy", "category": "active"}),
        ),
        row(
            json!({}),
            json!({}),
            json!({"state": "legacy", "category": "active"}),
        ),
        row(json!({}), json!({}), json!({"state": null})),
    ];
    let g = groups(
        &t,
        Key::State,
        vec![state("open", "open"), state("done", "done")],
        &rows,
    )
    .unwrap();
    assert_eq!(
        keys_of(&g),
        vec![Some("open"), Some("done"), Some("legacy")]
    );
    assert_eq!(g[2].category.as_deref(), Some("active"));

    // A checkbox: Yes and No.
    let g = groups(&t, Key::Col(4), vec![], &rows).unwrap();
    assert_eq!(
        g.iter()
            .map(|x| (x.key.as_deref(), x.label.as_str()))
            .collect::<Vec<_>>(),
        vec![(Some("true"), "Yes"), (Some("false"), "No")]
    );

    // Free text: a column for rows without a value, then the values found, sorted.
    let rows = vec![
        row(json!({"1": "beta"}), json!({}), json!({})),
        row(json!({"1": "Alpha"}), json!({}), json!({})),
        row(json!({"1": "beta"}), json!({}), json!({})),
        row(json!({"1": ""}), json!({}), json!({})),
        row(json!({"1": null}), json!({}), json!({})),
    ];
    let g = groups(&t, Key::Col(1), vec![], &rows).unwrap();
    assert_eq!(keys_of(&g), vec![None, Some("Alpha"), Some("beta")]);
    assert_eq!(g[0].label, "No c1");

    // A choice: a column for rows without one, then every option in the options' order
    // with its colour, whether or not a row has it.
    let rows = vec![row(json!({"11": 32}), json!({}), json!({}))];
    let g = groups(&t, Key::Col(11), vec![], &rows).unwrap();
    assert_eq!(keys_of(&g), vec![None, Some("31"), Some("32")]);
    assert_eq!(
        g.iter()
            .map(|x| (x.label.as_str(), x.color.as_deref()))
            .collect::<Vec<_>>(),
        vec![
            ("No c11", None),
            ("low", Some("gray")),
            ("high", Some("red"))
        ]
    );
    assert_eq!(groups(&t, Key::Col(11), vec![], &[]).unwrap().len(), 3);
    let mut reordered = table();
    reordered.columns[10].choices.reverse();
    assert_eq!(
        keys_of(&groups(&reordered, Key::Col(11), vec![], &rows).unwrap()),
        vec![None, Some("32"), Some("31")]
    );

    // A relation with one target: the targets found, by title; unreadable and untitled
    // ones are named. The cell is a list; its first entry is the target.
    let b = "018f0000-0000-7000-8000-00000000000b";
    let c = "018f0000-0000-7000-8000-00000000000c";
    let rows = vec![
        row(
            json!({}),
            json!({"8": [{"id": UUID_A, "title": "Zeta", "access": true}]}),
            json!({}),
        ),
        row(
            json!({}),
            json!({"8": [{"id": b, "title": null, "access": false}]}),
            json!({}),
        ),
        row(
            json!({}),
            json!({"8": [{"id": c, "title": "", "access": true}]}),
            json!({}),
        ),
        row(
            json!({}),
            json!({"8": [{"id": UUID_A, "title": "Zeta", "access": true}]}),
            json!({}),
        ),
        row(json!({}), json!({"8": []}), json!({})),
        row(json!({}), json!({"8": null}), json!({})),
        row(json!({}), json!({"8": [{"title": "no id"}]}), json!({})),
        row(json!({}), json!({}), json!({})),
    ];
    let g = groups(&t, Key::Col(8), vec![], &rows).unwrap();
    assert_eq!(
        g.iter().map(|x| x.label.as_str()).collect::<Vec<_>>(),
        vec!["No c8", "No access", "Untitled", "Zeta"]
    );
    assert_eq!(g[3].key.as_deref(), Some(UUID_A));
    assert!(g.iter().all(|x| x.color.is_none()));

    assert!(groups(&t, Key::CreatedAt, vec![], &[]).is_err());
    assert!(groups(&t, Key::Col(99), vec![], &[]).is_err());
}

#[test]
fn each_aggregate_compiles_and_sums_need_a_number_column() {
    let cases = [
        ("count", None, "count(*)::float8", "Number of rows"),
        ("sum", Some(2), "sum(r.\"c_2\")::float8", "Sum of C2"),
        ("avg", Some(3), "avg(r.\"c_3\")::float8", "Average of C3"),
        ("min", Some(2), "min(r.\"c_2\")::float8", "Minimum of C2"),
        ("max", Some(3), "max(r.\"c_3\")::float8", "Maximum of C3"),
    ];
    for (agg, column, sql, name) in cases {
        let c = chart(json!({"type": "bar", "x": 1, "y": {"agg": agg, "column": column}}));
        assert_eq!(
            inner(&c.text),
            format!(
                "select nullif(r.\"c_1\", '') as x, null::text as s, {sql} as y, 1 as xo, 1 as so {FROM}\n         group by 1, 2 order by xo nulls last, x nulls last, so nulls last, s nulls last limit 2000"
            )
        );
        assert_eq!(c.y_name, name);
        assert!(c.params.is_empty() && !c.number);
    }
    // Counting ignores a column; without "y" a chart counts.
    let s = spec(json!({"chart": {"type": "bar", "x": 1, "y": {"agg": "count", "column": 2}}}));
    assert_eq!(s.chart.as_ref().unwrap().y, None);
    assert_eq!(
        spec(json!({"chart": {"type": "bar", "x": 1}}))
            .chart
            .unwrap()
            .agg,
        "count"
    );
    assert_eq!(
        spec(json!({"chart": {"type": "bar", "x": 1, "y": {}}}))
            .chart
            .unwrap()
            .agg,
        "count"
    );
    // Sum, average, minimum and maximum of anything but a number are refused.
    for agg in ["sum", "avg", "min", "max"] {
        for column in [1, 4, 5, 6, 7, 8] {
            let m =
                err(json!({"chart": {"type": "bar", "x": 1, "y": {"agg": agg, "column": column}}}));
            assert!(m.contains("needs a number column"), "{agg} {column}: {m}");
        }
        assert!(
            err(json!({"chart": {"type": "bar", "x": 1, "y": {"agg": agg}}}))
                .contains("needs a column")
        );
        assert!(
            err(json!({"chart": {"type": "bar", "x": 1, "y": {"agg": agg, "column": "state"}}}))
                .contains("a column of the source")
        );
    }
    for agg in ["median", "count(*)", "SUM", ""] {
        let m = err(json!({"chart": {"type": "bar", "x": 1, "y": {"agg": agg}}}));
        assert!(m.contains("count, sum"), "{m}");
    }
    assert!(
        err(
            json!({"chart": {"type": "bar", "x": 1, "y": {"agg": "sum", "column": 2, "sql": "x"}}})
        )
        .contains("unknown key")
    );
    assert!(
        err(json!({"chart": {"type": "bar", "x": 1, "y": "sum"}})).contains("must be an object")
    );
    assert_eq!(
        chart_sql(
            &tickets(),
            &validate(&tickets(), &json!({"chart": {"type": "bar", "x": "state"}})).unwrap()
        )
        .unwrap()
        .unwrap()
        .y_name,
        "Number of tickets"
    );
}

#[test]
fn charts_group_by_x_and_optionally_by_a_series() {
    // The label of each kind of column.
    let labels = [
        (json!(1), "nullif(r.\"c_1\", '')", "1"),
        (json!(2), "r.\"c_2\"::text", "min(r.\"c_2\")"),
        (json!(3), "r.\"c_3\"::text", "min(r.\"c_3\")"),
        (
            json!(4),
            "case when coalesce(r.\"c_4\", false) then 'Yes' else 'No' end",
            "1",
        ),
        (json!(5), "r.\"c_5\"::text", "1"),
        (
            json!(6),
            "to_char(r.\"c_6\" at time zone 'UTC', 'YYYY-MM-DD')",
            "1",
        ),
    ];
    for (x, label, order) in labels {
        let c = chart(json!({"type": "bar", "x": x}));
        assert!(inner(&c.text).starts_with(&format!("select {label} as x, null::text as s, count(*)::float8 as y, {order} as xo, 1 as so from")), "{}", c.text);
    }
    // A relation with one target groups by the target's title, read from the master row
    // through `edge`; unreadable targets are "No access", rows without a target are empty.
    let c = chart(json!({"type": "bar", "x": 8}));
    assert!(inner(&c.text).starts_with("select (select coalesce(ot.title, 'No access')"));
    assert!(
        c.text
            .contains("from edge e left join object ot on ot.id = e.dst and ot.deleted_at is null")
    );
    assert!(
        c.text
            .contains("where e.src = r.object_id and e.src_column = 8 and e.kind = 'relation'")
    );
    assert!(
        c.text
            .contains("order by e.position limit 1) as x, null::text as s")
    );
    assert!(!c.text.contains("\"c_8\""));

    // A choice groups by the label of its option, in the options' order.
    let c = chart(json!({"type": "bar", "x": 11}));
    assert!(inner(&c.text).starts_with(
        "select (select ch.label from column_choice ch where ch.id = r.\"c_11\") as x, \
         null::text as s, count(*)::float8 as y, \
         min((select ch.position from column_choice ch where ch.id = r.\"c_11\")) as xo, 1 as so from"
    ), "{}", c.text);
    let c = chart(json!({"type": "bar", "x": 4, "series": 11}));
    assert!(c.text.contains(
        "min((select ch.position from column_choice ch where ch.id = r.\"c_11\")) as so"
    ));
    assert!(
        c.text
            .contains("order by xo nulls last, x nulls last, so nulls last, s nulls last")
    );

    // One value per row on an axis: no files, no relation with several targets.
    for (axis, column, what) in [
        ("x", 9, "file column"),
        ("x", 12, "several values"),
        ("series", 9, "file column"),
        ("series", 12, "several values"),
        ("x", 7, "rich-text"),
        ("series", 7, "rich-text"),
    ] {
        let mut c = json!({"type": "bar", "x": 1});
        c[axis] = json!(column);
        let m = err(json!({ "chart": c }));
        assert!(m.contains(what) && m.contains(axis), "{axis} {column}: {m}");
    }

    // With a series: a second label; bar and line keep it, pie and number drop it.
    let c = chart(json!({"type": "line", "x": 5, "series": 4}));
    assert!(inner(&c.text).starts_with("select r.\"c_5\"::text as x, case when coalesce(r.\"c_4\", false) then 'Yes' else 'No' end as s, count(*)::float8 as y, 1 as xo, 1 as so"));
    assert_eq!(
        spec(json!({"chart": {"type": "bar", "x": 1, "series": 4}}))
            .chart
            .unwrap()
            .series,
        Some(Key::Col(4))
    );
    assert_eq!(
        spec(json!({"chart": {"type": "pie", "x": 1, "series": 4}}))
            .chart
            .unwrap()
            .series,
        None
    );
    assert_eq!(
        spec(json!({"chart": {"type": "bar", "x": 1, "series": null}}))
            .chart
            .unwrap()
            .series,
        None
    );

    // Rich text is neither x nor series; a chart needs x unless it is the number.
    assert!(err(json!({"chart": {"type": "bar", "x": 7}})).contains("rich-text"));
    assert!(err(json!({"chart": {"type": "bar", "x": 1, "series": 7}})).contains("rich-text"));
    assert!(err(json!({"chart": {"type": "bar"}})).contains("needs a column for x"));
    assert!(err(json!({"chart": {"type": "pie", "x": null}})).contains("needs a column for x"));
    for kind in [json!("radar"), json!(""), json!(null), json!(3)] {
        assert!(err(json!({"chart": {"type": kind, "x": 1}})).contains("bar, line, pie or number"));
    }
    assert!(
        err(json!({"chart": {"type": "bar", "x": 1, "colour": "red"}})).contains("unknown key")
    );
    assert!(err(json!({"chart": "bar"})).contains("must be an object"));

    // The filters of the view limit the chart; their values are bound.
    let s = spec(
        json!({"filters": [{"column": 2, "op": ">", "value": 10}, {"column": 1, "op": "contains", "value": "ac"}],
                        "chart": {"type": "bar", "x": 4, "y": {"agg": "sum", "column": 2}}}),
    );
    let c = chart_sql(&table(), &s).unwrap().unwrap();
    assert!(c.text.contains(&format!(
        "{FROM} and r.\"c_2\" > $1::bigint and r.\"c_1\" ilike $2"
    )));
    assert_eq!(
        c.params,
        vec![Some("10".to_string()), Some("%ac%".to_string())]
    );
    // Tickets stay inside their space.
    let c = chart_sql(
        &tickets(),
        &validate(&tickets(), &json!({"chart": {"type": "number"}})).unwrap(),
    )
    .unwrap()
    .unwrap();
    assert!(c.text.contains("from \"ticket\" r") && c.text.contains("o.container_id = $1::uuid"));
    assert_eq!(c.params, vec![Some(UUID_A.to_string())]);
    // No chart, nothing to run.
    assert!(chart_sql(&table(), &spec(json!({}))).unwrap().is_none());
    // A specification built by hand with a broken aggregate is refused, not run.
    let mut s = spec(json!({"chart": {"type": "bar", "x": 1}}));
    s.chart.as_mut().unwrap().agg = "sum".into();
    assert!(chart_sql(&table(), &s).is_err());
}

#[test]
fn the_single_number_has_no_x_and_no_series() {
    let s = spec(
        json!({"chart": {"type": "number", "x": 1, "series": 4, "y": {"agg": "avg", "column": 3}}}),
    );
    let c = s.chart.clone().unwrap();
    assert_eq!(
        (c.x, c.series, c.agg.as_str(), c.y),
        (None, None, "avg", Some(3))
    );
    let sql = chart_sql(&table(), &s).unwrap().unwrap();
    assert_eq!(
        sql.text,
        format!("select avg(r.\"c_3\")::float8 as y, count(*) as n {FROM}")
    );
    assert!(sql.number);
    assert_eq!(sql.y_name, "Average of C3");
    assert!(
        chart(json!({"type": "number"}))
            .text
            .starts_with("select count(*)::float8 as y, count(*) as n from")
    );
}

#[test]
fn chart_rows_become_labels_and_one_data_list_per_series() {
    let s = |v: &str| Some(v.to_string());
    let with_series = Chart {
        kind: "bar".into(),
        x: Some(Key::Col(1)),
        agg: "count".into(),
        y: None,
        series: Some(Key::Col(4)),
    };
    let rows = vec![
        (s("a"), s("Yes"), Some(1.0)),
        (s("a"), s("No"), Some(2.0)),
        (s("b"), s("Yes"), Some(3.0)),
        (None, None, Some(4.0)),
    ];
    // In an order given, the series stand in it whichever label they first come under.
    let ordered = chart_data_in(
        &with_series,
        "Number of rows",
        rows.clone(),
        vec![None, s("No")],
    );
    let names: Vec<&str> = ordered["series"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect();
    assert_eq!(names, ["(empty)", "No", "Yes"]);
    assert_eq!(ordered["series"][1]["data"], json!([2.0, null, null]));
    assert_eq!(
        chart_data(&with_series, "Number of rows", rows),
        json!({"type": "bar", "y": "Number of rows", "labels": ["a", "b", "(empty)"],
               "series": [{"name": "Yes", "data": [1.0, 3.0, null]},
                          {"name": "No", "data": [2.0, null, null]},
                          {"name": "(empty)", "data": [null, null, 4.0]}]})
    );
    let plain = Chart {
        series: None,
        ..with_series
    };
    assert_eq!(
        chart_data(
            &plain,
            "Sum of C2",
            vec![(s("a"), None, Some(1.5)), (s("b"), None, None)]
        ),
        json!({"type": "bar", "y": "Sum of C2", "labels": ["a", "b"], "series": [{"name": "Sum of C2", "data": [1.5, null]}]})
    );
    assert_eq!(
        chart_data(&plain, "y", vec![]),
        json!({"type": "bar", "y": "y", "labels": [], "series": []})
    );
}

#[test]
fn empty_oversized_nested_and_malformed_specifications() {
    // Empty: everything is optional, and null means absent.
    for raw in [
        json!({}),
        json!({"filters": [], "sorts": null, "columns": [], "group_by": null, "date": null, "chart": null}),
    ] {
        let s = spec(raw);
        assert!(s.filters.is_empty() && s.sorts.is_empty() && s.columns.is_empty());
        assert!(s.group_by.is_none() && s.date.is_none() && s.chart.is_none());
        assert_eq!(s.to_json(), json!({}));
    }
    // Not an object, or with keys nobody knows.
    for raw in [json!([1, 2]), json!("x"), json!(null), json!(7)] {
        assert!(err(raw).contains("must be an object"));
    }
    assert!(err(json!({"sql": "select 1"})).contains("unknown key \"sql\""));
    assert!(
        err(json!({"filters": [{"column": 1, "op": "empty", "raw": "1=1"}]}))
            .contains("unknown key")
    );
    assert!(err(json!({"filters": {"column": 1}})).contains("must be a list"));
    assert!(err(json!({"filters": ["x"]})).contains("must be an object"));
    // Oversized: more than fifty entries in a list, or more text than a view may hold.
    let many: Vec<Value> = (0..51)
        .map(|_| json!({"column": 1, "op": "empty"}))
        .collect();
    assert!(err(json!({ "filters": many })).contains("too many"));
    let fifty: Vec<Value> = (0..50)
        .map(|_| json!({"column": 1, "op": "empty"}))
        .collect();
    assert_eq!(spec(json!({ "filters": fifty })).filters.len(), 50);
    assert!(err(json!({"columns": vec![1; 51]})).contains("too many"));
    let big = "x".repeat(MAX_SPEC_BYTES);
    assert!(
        err(json!({"filters": [{"column": 1, "op": "equals", "value": big}]}))
            .contains("too large")
    );
    // Deeply nested: a value is a scalar, so depth is refused wherever it appears.
    let mut deep = json!(1);
    for _ in 0..100 {
        deep = json!([deep]);
    }
    assert!(
        err(json!({"filters": [{"column": 1, "op": "equals", "value": deep.clone()}]}))
            .contains("must be text")
    );
    assert!(err(json!({"chart": {"type": "bar", "x": deep.clone()}})).contains("unknown column"));
    assert!(err(json!({ "group_by": deep })).contains("unknown column"));
    // Malformed or bottomless JSON never becomes a specification: parsing it is an
    // error, not a panic.
    for text in [
        "{",
        "{\"filters\": [}",
        "",
        "{\"a\": 1,}",
        &"[".repeat(100_000),
    ] {
        assert!(serde_json::from_str::<Value>(text).is_err());
    }
}

#[test]
fn a_specification_is_stored_in_one_canonical_form() {
    let v = json!({
        "filters": [{"column": "1", "op": "contains", "value": "acme"},
                    {"column": "state", "op": "is", "value": "open"},
                    {"column": 2, "op": "between", "value": 1, "value2": "9"},
                    {"column": 8, "op": "contains_any", "value": UUID_A, "label": "Acme"}],
        "sorts": [{"column": 2, "dir": "desc"}, {"column": "created_at"}],
        "columns": [1, "2", 3],
        "group_by": "state",
        "date": 5,
        "chart": {"type": "bar", "x": 1, "y": {"agg": "sum", "column": 2}, "series": null},
    });
    let s = spec(v);
    let stored = s.to_json();
    assert_eq!(
        stored,
        json!({
            "filters": [{"column": 1, "op": "contains", "value": "acme"},
                        {"column": "state", "op": "is", "value": "open"},
                        {"column": 2, "op": "between", "value": 1, "value2": "9"},
                        {"column": 8, "op": "contains_any", "value": [UUID_A], "label": "Acme"}],
            "sorts": [{"column": 2, "dir": "desc"}, {"column": "created_at", "dir": "asc"}],
            "columns": [1, 2, 3],
            "group_by": "state",
            "date": 5,
            "chart": {"type": "bar", "x": 1, "y": {"agg": "sum", "column": 2}, "series": null},
        })
    );
    assert_eq!(spec(stored.clone()).to_json(), stored);
    let q = s.query();
    assert_eq!(
        (q.page, q.size, q.cap, q.moves),
        (1, MANY, Some(MANY), false)
    );
    assert_eq!(q.filters.len(), 4);
}

#[test]
fn names_renderers_and_the_start_of_a_new_view() {
    assert_eq!(clean_name("  Roadmap ").unwrap(), "Roadmap");
    assert!(clean_name(" ").is_err());
    assert!(clean_name(&"x".repeat(80)).is_ok());
    assert!(clean_name(&"x".repeat(81)).is_err());
    for r in RENDERERS {
        assert!(check_renderer(r).is_ok());
    }
    assert!(matches!(
        check_renderer("pivot"),
        Err(AppError::BadRequest(_))
    ));

    let t = table();
    assert_eq!(starting_config(&t, "grid"), json!({}));
    // A select column is what a board groups by first; without one, the first other column
    // that can group and is not the title.
    assert_eq!(starting_config(&t, "board"), json!({"group_by": 11}));
    assert_eq!(starting_config(&t, "calendar"), json!({"date": 5}));
    assert_eq!(
        starting_config(&t, "chart"),
        json!({"chart": {"type": "bar", "x": 11, "y": {"agg": "count"}}})
    );
    let mut plain = table();
    plain.columns.retain(|c| c.kind != "choice");
    assert_eq!(starting_config(&plain, "board"), json!({"group_by": 4}));
    plain.columns.retain(|c| c.id != 4);
    assert_eq!(starting_config(&plain, "board"), json!({"group_by": 8}));
    // A relation with several targets and a file column never start a board.
    plain.columns.retain(|c| c.id != 8 && c.id != 10);
    assert_eq!(starting_config(&plain, "board"), json!({}));
    assert_eq!(
        starting_config(&tickets(), "board"),
        json!({"group_by": "state"})
    );
    assert_eq!(
        starting_config(&tickets(), "chart")["chart"]["x"],
        json!("state")
    );
    // A table with nothing fitting starts empty; a chart falls back to the primary column.
    let mut bare = table();
    bare.columns.retain(|c| c.id <= 2);
    assert_eq!(starting_config(&bare, "board"), json!({}));
    assert_eq!(starting_config(&bare, "calendar"), json!({}));
    assert_eq!(starting_config(&bare, "chart")["chart"]["x"], json!(1));
    // Every start is itself a valid specification.
    for t in [table(), tickets(), bare] {
        for r in RENDERERS {
            assert!(validate(&t, &starting_config(&t, r)).is_ok(), "{r}");
        }
    }
}

#[test]
fn a_calendar_filters_its_date_column_to_the_range() {
    use time::macros::date;
    let t = table();
    let (from, to) = (date!(2026 - 02 - 01), date!(2026 - 02 - 28));
    assert!(
        calendar_query(&t, &spec(json!({})), from, to)
            .unwrap()
            .is_none()
    );
    let s = spec(
        json!({"date": 5, "filters": [{"column": 4, "op": "is", "value": true}], "sorts": [{"column": 1}]}),
    );
    let q = calendar_query(&t, &s, from, to).unwrap().unwrap();
    assert_eq!(q.sorts, vec![(Key::Col(5), true), (Key::Col(1), true)]);
    let (sql, params) = where_sql(&t, &q).unwrap();
    assert!(sql.ends_with("r.\"c_5\" between $2::date and $3::date"));
    assert_eq!(
        &params[1..],
        &[
            Some("2026-02-01".to_string()),
            Some("2026-02-28".to_string())
        ]
    );
    // A timestamp belongs to the UTC day it starts on: up to the start of the next day.
    let q = calendar_query(&t, &spec(json!({"date": 6})), from, to)
        .unwrap()
        .unwrap();
    let (_, params) = where_sql(&t, &q).unwrap();
    assert_eq!(
        params,
        vec![
            Some("2026-02-01T00:00:00Z".to_string()),
            Some("2026-03-01T00:00:00Z".to_string())
        ]
    );
    let last = time::Date::MAX;
    let q = calendar_query(&t, &spec(json!({"date": 6})), last, last)
        .unwrap()
        .unwrap();
    assert_eq!(
        q.filters[0].value2,
        Some(json!(format!("{last}T00:00:00Z")))
    );

    assert_eq!(
        calendar_range(Some("2026-02-01"), Some("2026-02-28")).unwrap(),
        (from, to)
    );
    assert!(calendar_range(Some("2026-02-01"), Some("2026-04-04")).is_ok());
    for (a, b) in [
        (None, Some("2026-02-01")),
        (Some("2026-02-01"), None),
        (Some("2026-02-30"), Some("2026-03-01")),
        (Some("01.02.2026"), Some("2026-03-01")),
        (Some("2026-03-01"), Some("2026-02-01")),
        (Some("2026-02-01"), Some("2026-04-05")),
    ] {
        assert!(
            matches!(calendar_range(a, b), Err(AppError::BadRequest(_))),
            "{a:?} {b:?}"
        );
    }
}

proptest! {
    /// Whatever the values of a specification are, the compiled SQL is the same text as
    /// for any other values; the values are in the bind list.
    #[test]
    fn values_of_a_specification_appear_only_in_the_bind_list(text in ".*", label in ".{0,40}", n in any::<i64>()) {
        let t = table();
        let build = |text: &str, label: &str, n: i64| {
            let raw = json!({
                "filters": [{"column": 1, "op": "equals", "value": text},
                            {"column": 7, "op": "contains", "value": text},
                            {"column": "state", "op": "is", "value": text},
                            {"column": 2, "op": "between", "value": n, "value2": n},
                            {"column": 8, "op": "contains_any", "value": UUID_A, "label": label}],
                "chart": {"type": "bar", "x": 1, "y": {"agg": "sum", "column": 2}, "series": 4},
            });
            let s = validate(&t, &raw).unwrap();
            (chart_sql(&t, &s).unwrap().unwrap(), where_sql(&t, &s.query()).unwrap())
        };
        let (chart, (wh, params)) = build(&text, &label, n);
        let (ref_chart, (ref_wh, _)) = build("reference", "label", 1);
        prop_assert_eq!(&chart.text, &ref_chart.text);
        prop_assert_eq!(&wh, &ref_wh);
        prop_assert_eq!(&chart.params, &params);
        prop_assert_eq!(params[0].clone(), Some(text.clone()));
        prop_assert_eq!(params[2].clone(), Some(text.clone()));
        prop_assert_eq!(params[3].clone(), Some(n.to_string()));
        // The label of a filter is shown, never compiled.
        prop_assert!(!params.contains(&Some(label.clone())) || label == text || label == n.to_string() || label == UUID_A);
    }

    /// Every identifier of a compiled chart is a name of the catalog and matches the
    /// pattern; with a catalog name that does not match, nothing is compiled.
    #[test]
    fn identifiers_of_a_chart_come_from_the_catalog_only(
        names in proptest::collection::vec("[a-z_][a-z0-9_]{0,12}|[ -~]{1,8}", 4),
        kind in 0usize..4, agg in 0usize..5, series in any::<bool>(), by_choice in any::<bool>(),
    ) {
        let mut t = table();
        t.pg_table = names[0].clone();
        t.columns = vec![
            Column { pg_name: names[1].clone(), ..col(1, "text") },
            Column { pg_name: names[2].clone(), ..col(2, "integer") },
            // The name of a relation column is never written: its values are in `edge`.
            Column { pg_name: "not\" a name".into(), ..relation(8) },
            Column { pg_name: names[3].clone(), choices: vec![choice(31, "low", "gray")], ..col(11, "choice") },
        ];
        let x = if by_choice { 11 } else { 8 };
        let chart_type = ["bar", "line", "pie", "number"][kind];
        let aggregate = ["count", "sum", "avg", "min", "max"][agg];
        let series = if series { json!(1) } else { json!(null) };
        let raw = json!({
            "filters": [{"column": 1, "op": "contains", "value": "x"}],
            "chart": {"type": chart_type, "x": x,
                      "y": {"agg": aggregate, "column": 2},
                      "series": series},
        });
        let s = validate(&t, &raw).unwrap();
        let mut used: Vec<&String> = vec![&names[0], &names[1]];
        if agg != 0 {
            used.push(&names[2]);
        }
        if kind != 3 && by_choice {
            used.push(&names[3]);
        }
        let all_valid = used.iter().all(|n| valid_identifier(n));
        match chart_sql(&t, &s) {
            Ok(Some(c)) => {
                prop_assert!(all_valid, "{:?}", names);
                let catalog = catalog_names(&t);
                for id in identifiers(&c.text) {
                    prop_assert!(valid_identifier(&id), "{}", id);
                    prop_assert!(catalog.contains(&id), "{} is not in the catalog", id);
                }
            }
            Ok(None) => prop_assert!(false, "a chart was asked for"),
            Err(_) => prop_assert!(!all_valid, "{:?}", names),
        }
    }
}

#[test]
fn a_filter_on_a_choice_names_an_option_of_that_column() {
    let s = spec(json!({"filters": [
        {"column": 11, "op": "is", "value": 31},
        {"column": 11, "op": "is_not", "value": "32"},
        {"column": 11, "op": "is_empty"},
        {"column": 11, "op": "is"},
    ]}));
    let (sql, params) = where_sql(&table(), &s.query()).unwrap();
    assert_eq!(
        sql,
        "o.deleted_at is null and r.\"c_11\" = $1::int and r.\"c_11\" is distinct from $2::int \
         and r.\"c_11\" is null and r.\"c_11\" is null"
    );
    assert_eq!(params, vec![Some("31".to_string()), Some("32".to_string())]);
    // An id that is no option of this column (removed since, or another column's).
    for value in [json!(33), json!(0), json!(-1)] {
        let m = err(json!({"filters": [{"column": 11, "op": "is", "value": value}]}));
        assert_eq!(m, "a filter: the value is not an option of C11");
    }
}

#[test]
fn a_filter_on_a_relation_takes_a_list_and_is_stored_as_one() {
    let b = "018f0000-0000-7000-8000-00000000000b";
    let s = spec(json!({"filters": [
        {"column": 12, "op": "contains_all", "value": [b, UUID_A, b], "label": "Beta, Alpha"},
        {"column": 8, "op": "contains_any", "value": UUID_A},
        {"column": 9, "op": "is_empty"},
    ]}));
    // Without duplicates, and one id as a list of one.
    assert_eq!(
        s.to_json()["filters"],
        json!([
            {"column": 12, "op": "contains_all", "value": [b, UUID_A], "label": "Beta, Alpha"},
            {"column": 8, "op": "contains_any", "value": [UUID_A]},
            {"column": 9, "op": "is_empty"},
        ])
    );
    // The canonical form validates to itself.
    assert_eq!(spec(s.to_json()).to_json(), s.to_json());
    let (sql, params) = where_sql(&table(), &s.query()).unwrap();
    assert_eq!(
        sql.matches("from edge e where e.src = r.object_id").count(),
        3
    );
    assert_eq!(
        params,
        vec![
            Some(format!("{{{b},{UUID_A}}}")),
            Some(format!("{{{UUID_A}}}"))
        ]
    );
    // A list is a value of relation and file columns only, and holds ids only.
    assert!(
        err(json!({"filters": [{"column": 1, "op": "equals", "value": [UUID_A]}]}))
            .contains("must be text")
    );
    assert!(
        err(json!({"filters": [{"column": 12, "op": "contains_any", "value": ["x"]}]}))
            .contains("list of ids")
    );
    assert!(
        err(json!({"filters": [{"column": 12, "op": "contains_any", "value": {"id": UUID_A}}]}))
            .contains("must be text")
    );
    // The old single-valued "is" is gone for relations; "created by" keeps it.
    assert!(
        err(json!({"filters": [{"column": 8, "op": "is", "value": UUID_A}]}))
            .contains("not an operator")
    );
    assert!(
        validate(
            &table(),
            &json!({"filters": [{"column": "created_by", "op": "is", "value": UUID_A}]})
        )
        .is_ok()
    );
}

#[test]
fn a_chart_by_a_choice_carries_the_colours_of_the_options() {
    let t = table();
    let s = spec(json!({"chart": {"type": "bar", "x": 11}}));
    let c = s.chart.clone().unwrap();
    let rows = vec![
        (Some("low".to_string()), None, Some(2.0)),
        (Some("high".to_string()), None, Some(1.0)),
        (None, None, Some(4.0)),
    ];
    let data = with_colors(&t, &c, chart_data(&c, "Number of rows", rows));
    assert_eq!(data["labels"], json!(["low", "high", "(empty)"]));
    assert_eq!(data["colors"], json!(["gray", "red", null]));
    assert!(data["series"][0].get("color").is_none());

    // As the series: one colour per series; the x axis keeps the palette.
    let s = spec(json!({"chart": {"type": "bar", "x": 4, "series": 11}}));
    let c = s.chart.clone().unwrap();
    let rows = vec![
        (Some("Yes".to_string()), Some("high".to_string()), Some(1.0)),
        (Some("Yes".to_string()), None, Some(1.0)),
    ];
    let data = with_colors(&t, &c, chart_data(&c, "Number of rows", rows));
    assert!(data.get("colors").is_none());
    assert_eq!(data["series"][0]["color"], json!("red"));
    assert!(data["series"][1].get("color").is_none());

    // Any other column: nothing is added.
    let s = spec(json!({"chart": {"type": "bar", "x": 1, "series": "state"}}));
    let c = s.chart.clone().unwrap();
    let plain = chart_data(
        &c,
        "y",
        vec![(Some("a".into()), Some("open".into()), Some(1.0))],
    );
    assert_eq!(with_colors(&t, &c, plain.clone()), plain);
}
