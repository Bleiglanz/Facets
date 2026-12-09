//! Unit tests of `rowsql`.

use super::fixtures::*;
use super::*;
use proptest::prelude::*;

const ALL_OPS: [&str; 9] = [
    "contains", "equals", "empty", "=", "<", ">", "between", "is", "is_not",
];

fn query(filters: Vec<Filter>) -> RowQuery {
    RowQuery {
        page: 1,
        size: 50,
        filters,
        ..RowQuery::default()
    }
}

fn some(v: &str) -> Option<String> {
    Some(v.to_string())
}

#[test]
fn identifiers_are_validated() {
    assert_eq!(ident("row_12").unwrap(), "\"row_12\"");
    assert_eq!(ident("c_3").unwrap(), "\"c_3\"");
    assert_eq!(ident("_x").unwrap(), "\"_x\"");
    for bad in ["Row", "x\"; drop", "1abc", "", "a b", "a-b", "ä", "a\u{0}"] {
        assert!(ident(bad).is_err(), "{bad:?}");
    }
    assert!(ident(&"a".repeat(63)).is_ok());
    assert!(ident(&"a".repeat(64)).is_err());
}

#[test]
fn keys_come_from_ids_and_the_three_pseudo_columns() {
    assert_eq!(Key::from_json(&json!(3)), Some(Key::Col(3)));
    assert_eq!(Key::from_json(&json!("3")), Some(Key::Col(3)));
    assert_eq!(Key::from_json(&json!("state")), Some(Key::State));
    assert_eq!(Key::from_json(&json!("created_at")), Some(Key::CreatedAt));
    assert_eq!(Key::from_json(&json!("created_by")), Some(Key::CreatedBy));
    for bad in [
        json!("c_1"),
        json!(1.5),
        json!(null),
        json!([1]),
        json!(i64::MAX),
    ] {
        assert_eq!(Key::from_json(&bad), None, "{bad}");
    }
    for k in [Key::Col(7), Key::State, Key::CreatedAt, Key::CreatedBy] {
        assert_eq!(Key::from_json(&k.to_json()), Some(k));
    }
    let t = table();
    assert_eq!(Key::Col(2).kind(&t).unwrap(), "integer");
    assert_eq!(Key::State.kind(&t).unwrap(), "state");
    assert_eq!(Key::CreatedAt.kind(&t).unwrap(), "timestamp");
    assert_eq!(Key::CreatedBy.kind(&t).unwrap(), "relation");
    assert!(Key::Col(99).kind(&t).is_err());
    assert!(serde_json::from_str::<Key>("\"nope\"").is_err());
    assert_eq!(serde_json::from_str::<Key>("4").unwrap(), Key::Col(4));
}

/// (key, operator, value, value2, the condition, the bound values)
type Case = (
    Key,
    &'static str,
    Option<Value>,
    Option<Value>,
    &'static str,
    Vec<Option<String>>,
);

fn cases() -> Vec<Case> {
    let a = UUID_A;
    vec![
        (
            Key::Col(1),
            "contains",
            Some(json!("ac%m_e\\")),
            None,
            "r.\"c_1\" ilike $1",
            vec![some("%ac\\%m\\_e\\\\%")],
        ),
        (
            Key::Col(1),
            "contains",
            None,
            None,
            "r.\"c_1\" ilike $1",
            vec![some("%%")],
        ),
        (
            Key::Col(1),
            "equals",
            Some(json!("Acme")),
            None,
            "r.\"c_1\" = $1",
            vec![some("Acme")],
        ),
        (
            Key::Col(1),
            "equals",
            Some(json!(12)),
            None,
            "r.\"c_1\" = $1",
            vec![some("12")],
        ),
        (
            Key::Col(1),
            "empty",
            None,
            None,
            "coalesce(r.\"c_1\", '') = ''",
            vec![],
        ),
        (
            Key::Col(7),
            "contains",
            Some(json!("x")),
            None,
            "r.\"c_7\" ilike $1",
            vec![some("%x%")],
        ),
        (
            Key::Col(7),
            "equals",
            Some(json!("x")),
            None,
            "r.\"c_7\" = $1",
            vec![some("x")],
        ),
        (
            Key::Col(7),
            "empty",
            None,
            None,
            "coalesce(r.\"c_7\", '') = ''",
            vec![],
        ),
        (
            Key::Col(2),
            "=",
            Some(json!(5)),
            None,
            "r.\"c_2\" = $1::bigint",
            vec![some("5")],
        ),
        (
            Key::Col(2),
            "<",
            Some(json!("5")),
            None,
            "r.\"c_2\" < $1::bigint",
            vec![some("5")],
        ),
        (
            Key::Col(2),
            ">",
            Some(json!(5.0)),
            None,
            "r.\"c_2\" > $1::bigint",
            vec![some("5")],
        ),
        (
            Key::Col(2),
            "between",
            Some(json!(1)),
            Some(json!(9)),
            "r.\"c_2\" between $1::bigint and $2::bigint",
            vec![some("1"), some("9")],
        ),
        (
            Key::Col(3),
            "=",
            Some(json!(1.5)),
            None,
            "r.\"c_3\" = $1::numeric",
            vec![some("1.5")],
        ),
        (
            Key::Col(3),
            "<",
            Some(json!("2.25")),
            None,
            "r.\"c_3\" < $1::numeric",
            vec![some("2.25")],
        ),
        (
            Key::Col(3),
            ">",
            Some(json!(0)),
            None,
            "r.\"c_3\" > $1::numeric",
            vec![some("0")],
        ),
        (
            Key::Col(3),
            "between",
            Some(json!(1)),
            Some(json!("2.5")),
            "r.\"c_3\" between $1::numeric and $2::numeric",
            vec![some("1"), some("2.5")],
        ),
        (
            Key::Col(5),
            "=",
            Some(json!("2026-02-28")),
            None,
            "r.\"c_5\" = $1::date",
            vec![some("2026-02-28")],
        ),
        (
            Key::Col(5),
            "<",
            Some(json!("2026-02-28")),
            None,
            "r.\"c_5\" < $1::date",
            vec![some("2026-02-28")],
        ),
        (
            Key::Col(5),
            ">",
            Some(json!("2026-02-28")),
            None,
            "r.\"c_5\" > $1::date",
            vec![some("2026-02-28")],
        ),
        (
            Key::Col(5),
            "between",
            Some(json!("2026-01-01")),
            Some(json!("2026-01-31")),
            "r.\"c_5\" between $1::date and $2::date",
            vec![some("2026-01-01"), some("2026-01-31")],
        ),
        (
            Key::Col(6),
            "=",
            Some(json!("2026-02-28T10:00:00Z")),
            None,
            "r.\"c_6\" = $1::timestamptz",
            vec![some("2026-02-28T10:00:00Z")],
        ),
        (
            Key::Col(6),
            "<",
            Some(json!("2026-02-28")),
            None,
            "r.\"c_6\" < $1::timestamptz",
            vec![some("2026-02-28")],
        ),
        (
            Key::Col(6),
            ">",
            Some(json!("2026-02-28")),
            None,
            "r.\"c_6\" > $1::timestamptz",
            vec![some("2026-02-28")],
        ),
        (
            Key::Col(6),
            "between",
            Some(json!("2026-01-01")),
            Some(json!("2026-02-01")),
            "r.\"c_6\" between $1::timestamptz and $2::timestamptz",
            vec![some("2026-01-01"), some("2026-02-01")],
        ),
        (
            Key::Col(4),
            "is",
            Some(json!(true)),
            None,
            "coalesce(r.\"c_4\", false) = $1::boolean",
            vec![some("true")],
        ),
        (
            Key::Col(4),
            "is",
            Some(json!(false)),
            None,
            "coalesce(r.\"c_4\", false) = $1::boolean",
            vec![some("false")],
        ),
        (
            Key::Col(8),
            "is",
            Some(json!(a)),
            None,
            "r.\"c_8\" = $1::uuid",
            vec![some(a)],
        ),
        (Key::Col(8), "is", None, None, "r.\"c_8\" is null", vec![]),
        (
            Key::Col(8),
            "is",
            Some(json!("")),
            None,
            "r.\"c_8\" is null",
            vec![],
        ),
        (
            Key::State,
            "is",
            Some(json!("open")),
            None,
            "ws.name = $1",
            vec![some("open")],
        ),
        (
            Key::State,
            "is_not",
            Some(json!("done")),
            None,
            "ws.name is distinct from $1",
            vec![some("done")],
        ),
        (
            Key::CreatedAt,
            ">",
            Some(json!("2026-01-01")),
            None,
            "o.created_at > $1::timestamptz",
            vec![some("2026-01-01")],
        ),
        (
            Key::CreatedAt,
            "=",
            Some(json!("2026-01-01")),
            None,
            "o.created_at = $1::timestamptz",
            vec![some("2026-01-01")],
        ),
        (
            Key::CreatedAt,
            "<",
            Some(json!("2026-01-01")),
            None,
            "o.created_at < $1::timestamptz",
            vec![some("2026-01-01")],
        ),
        (
            Key::CreatedAt,
            "between",
            Some(json!("2026-01-01")),
            Some(json!("2026-02-01")),
            "o.created_at between $1::timestamptz and $2::timestamptz",
            vec![some("2026-01-01"), some("2026-02-01")],
        ),
        (
            Key::CreatedBy,
            "is",
            Some(json!(a)),
            None,
            "o.created_by = $1::uuid",
            vec![some(a)],
        ),
    ]
}

#[test]
fn every_operator_compiles_for_the_kinds_it_is_allowed_for() {
    let t = table();
    for (key, op, value, value2, cond, binds) in cases() {
        let q = query(vec![filter(key, op, value.clone(), value2)]);
        let (sql, params) = where_sql(&t, &q).unwrap_or_else(|e| panic!("{key:?} {op}: {e:?}"));
        assert_eq!(
            sql,
            format!("o.deleted_at is null and {cond}"),
            "{key:?} {op} {value:?}"
        );
        assert_eq!(params, binds, "{key:?} {op} {value:?}");
    }
    // Every allowed pair of the operator table has a case above.
    let covered = cases();
    for (key, kind) in keys_and_kinds() {
        for op in ops_of(kind) {
            assert!(
                covered.iter().any(|c| c.0 == key && c.1 == *op),
                "no case for {kind} {op}"
            );
        }
    }
}

fn keys_and_kinds() -> Vec<(Key, &'static str)> {
    vec![
        (Key::Col(1), "text"),
        (Key::Col(2), "integer"),
        (Key::Col(3), "numeric"),
        (Key::Col(4), "boolean"),
        (Key::Col(5), "date"),
        (Key::Col(6), "timestamp"),
        (Key::Col(7), "richtext"),
        (Key::Col(8), "relation"),
        (Key::State, "state"),
        (Key::CreatedAt, "timestamp"),
        (Key::CreatedBy, "relation"),
    ]
}

#[test]
fn every_operator_is_rejected_for_the_kinds_it_is_not_allowed_for() {
    let t = table();
    let mut rejected = 0;
    for (key, kind) in keys_and_kinds() {
        assert_eq!(key.kind(&t).unwrap(), kind);
        for op in ALL_OPS.iter().chain(&["", "like", "; drop table x", "IS"]) {
            if ops_of(kind).contains(op) {
                continue;
            }
            let q = query(vec![filter(key, op, Some(json!("1")), Some(json!("2")))]);
            match where_sql(&t, &q) {
                Err(AppError::BadRequest(m)) => assert!(m.contains("not available"), "{m}"),
                other => panic!("{kind} {op}: {other:?}"),
            }
            rejected += 1;
        }
    }
    assert!(rejected > 60);
    assert!(ops_of("unknown").is_empty());
}

#[test]
fn filters_on_unknown_and_dropped_columns_and_misfit_values_are_rejected() {
    let mut t = table();
    let on = |t: &Table, f: Filter| where_sql(t, &query(vec![f]));
    assert!(on(&t, filter(Key::Col(99), "equals", Some(json!("x")), None)).is_err());
    assert!(on(&t, filter(Key::Col(2), "=", Some(json!("abc")), None)).is_err());
    assert!(on(&t, filter(Key::Col(4), "is", Some(json!("yes")), None)).is_err());
    assert!(
        on(
            &t,
            filter(Key::Col(8), "is", Some(json!("not-a-uuid")), None)
        )
        .is_err()
    );
    assert!(
        on(
            &t,
            filter(Key::Col(1), "equals", Some(json!({"a": 1})), None)
        )
        .is_err()
    );
    // A dropped column is no longer in the catalog that is passed in.
    assert!(on(&t, filter(Key::Col(3), "=", Some(json!(1)), None)).is_ok());
    t.columns.retain(|c| c.id != 3);
    assert!(on(&t, filter(Key::Col(3), "=", Some(json!(1)), None)).is_err());
    assert!(!cells_expr(&t, "r").unwrap().contains("c_3"));
}

#[test]
fn several_filters_and_the_space_of_tickets_number_their_values_in_order() {
    let q = query(vec![
        filter(Key::Col(1), "contains", Some(json!("a")), None),
        filter(Key::Col(2), "between", Some(json!(1)), Some(json!(2))),
        filter(Key::State, "is", Some(json!("open")), None),
    ]);
    let (sql, params) = where_sql(&tickets(), &q).unwrap();
    assert_eq!(
        sql,
        "o.deleted_at is null and o.container_id = $1::uuid and r.\"c_1\" ilike $2 \
         and r.\"c_2\" between $3::bigint and $4::bigint and ws.name = $5"
    );
    assert_eq!(
        params,
        vec![
            some(UUID_A),
            some("%a%"),
            some("1"),
            some("2"),
            some("open")
        ]
    );
}

#[test]
fn the_global_search_looks_in_text_and_rich_text_columns_only() {
    let t = table();
    let mut q = query(vec![]);
    q.q = Some("  50%  ".into());
    let (sql, params) = where_sql(&t, &q).unwrap();
    assert_eq!(
        sql,
        "o.deleted_at is null and (r.\"c_1\" ilike $1 or r.\"c_7\" ilike $1 or r.\"c_11\" ilike $1)"
    );
    assert_eq!(params, vec![some("%50\\%%")]);
    // Blank search text is no search.
    q.q = Some("   ".into());
    assert_eq!(where_sql(&t, &q).unwrap().0, "o.deleted_at is null");
    // Without a text column nothing can match.
    let mut numbers = table();
    numbers.columns.retain(|c| c.kind == "integer");
    q.q = Some("x".into());
    assert_eq!(
        where_sql(&numbers, &q).unwrap().0,
        "o.deleted_at is null and false"
    );
    // Search and filters combine.
    let mut q = query(vec![filter(Key::Col(4), "is", Some(json!(true)), None)]);
    q.q = Some("x".into());
    let (sql, params) = where_sql(&t, &q).unwrap();
    assert!(sql.ends_with(
        "= $1::boolean and (r.\"c_1\" ilike $2 or r.\"c_7\" ilike $2 or r.\"c_11\" ilike $2)"
    ));
    assert_eq!(params.len(), 2);
}

#[test]
fn sorting_takes_several_keys_and_always_ends_stable() {
    let t = table();
    assert_eq!(order_by(&t, &[]).unwrap(), "o.created_at, o.id");
    let by = order_by(
        &t,
        &[
            (Key::Col(1), true),
            (Key::Col(2), false),
            (Key::Col(8), true),
            (Key::State, false),
            (Key::CreatedAt, true),
            (Key::CreatedBy, false),
            (Key::Col(7), true),
        ],
    )
    .unwrap();
    assert_eq!(
        by,
        "lower(r.\"c_1\") asc nulls last, r.\"c_2\" desc nulls last, \
         (select t.\"c_20\" from \"row_2\" t where t.object_id = r.\"c_8\") asc nulls last, \
         ws.position desc nulls last, o.created_at asc nulls last, \
         (select p.name from principal p where p.object_id = o.created_by) desc nulls last, \
         lower(r.\"c_7\") asc nulls last, o.created_at, o.id"
    );
    // A relation whose target has no title sorts by the id.
    let mut t2 = table();
    t2.columns[7].target_primary = None;
    assert_eq!(
        order_by(&t2, &[(Key::Col(8), true)]).unwrap(),
        "r.\"c_8\" asc nulls last, o.created_at, o.id"
    );
    assert!(order_by(&t, &[(Key::Col(99), true)]).is_err());
}

#[test]
fn paging_clamps_the_size_and_computes_the_last_page() {
    let q = |page, size, cap| RowQuery {
        page,
        size,
        cap,
        ..RowQuery::default()
    };
    let p = |page, size, cap, total| paging(&q(page, size, cap), total);
    assert_eq!(
        p(1, 50, None, 0),
        Paging {
            size: 50,
            page: 1,
            offset: 0,
            last_page: 1
        }
    );
    assert_eq!(
        p(3, 50, None, 101),
        Paging {
            size: 50,
            page: 3,
            offset: 100,
            last_page: 3
        }
    );
    assert_eq!(p(2, 50, None, 100).last_page, 2);
    // A grid page is 1 to 200 rows; a page before the first is the first.
    assert_eq!(
        p(0, 0, None, 10),
        Paging {
            size: 1,
            page: 1,
            offset: 0,
            last_page: 10
        }
    );
    assert_eq!(p(-4, 5000, None, 10).size, 200);
    // Boards and calendars ask for more, up to 2000.
    assert_eq!(p(1, 500, Some(500), 10).size, 500);
    assert_eq!(p(1, 9000, Some(9000), 10).size, 2000);
    assert_eq!(p(1, 50, Some(0), 10).size, 1);
    assert_eq!(p(i64::MAX, 200, None, 1).offset, i64::MAX);
    assert_eq!(p(1, 50, None, -3).last_page, 1);
}

#[test]
fn the_row_queries_list_the_catalog_columns_and_bind_limit_and_offset() {
    let t = table();
    let mut q = query(vec![filter(Key::Col(1), "equals", Some(json!("x")), None)]);
    q.sorts = vec![(Key::Col(2), false)];
    let count = count_sql(&t, &q).unwrap();
    assert_eq!(
        count.text,
        format!(
            "select count(*) from \"row_1\" r join object o on o.id = r.object_id {STATE_JOIN} where o.deleted_at is null and r.\"c_1\" = $1"
        )
    );
    assert_eq!(count.params, vec![some("x")]);

    let page = paging(
        &RowQuery {
            page: 3,
            size: 25,
            ..RowQuery::default()
        },
        500,
    );
    let rows = rows_sql(&t, &q, page).unwrap();
    assert_eq!(rows.params, vec![some("x"), some("25"), some("50")]);
    assert!(rows.text.contains("limit $2::bigint offset $3::bigint"));
    assert!(
        rows.text
            .contains("order by r.\"c_2\" desc nulls last, o.created_at, o.id")
    );
    assert!(
        rows.text
            .contains("jsonb_build_object('state', ws.name, 'category', ws.category) as meta")
    );
    assert!(!rows.text.contains("required_right"));
    for c in &t.columns {
        assert!(
            rows.text
                .contains(&format!("'{}', r.\"{}\"", c.id, c.pg_name)),
            "{}",
            c.id
        );
    }
    // Relations give their target's title and whether it is readable; files also whether
    // they are images.
    assert!(
        rows.text
            .contains("(select t.\"c_20\" from \"row_2\" t join object ot")
    );
    assert!(
        rows.text
            .contains("from file fi where fi.object_id = r.\"c_9\"")
    );
    assert_eq!(rows.text.matches("'image'").count(), 1);

    // Boards ask for the moves; tickets carry their number.
    q.moves = true;
    let rows = rows_sql(&tickets(), &q, page).unwrap();
    assert!(
        rows.text
            .contains("'number', r.number) || jsonb_build_object('to'")
    );
    assert!(rows.text.contains("from \"ticket\" r"));
    assert_eq!(rows.params[0], some(UUID_A));

    let id: Uuid = "018f0000-0000-7000-8000-00000000000b".parse().unwrap();
    let one = row_sql(&t, id).unwrap();
    assert!(
        one.text
            .ends_with("where r.object_id = $1::uuid and o.deleted_at is null")
    );
    assert_eq!(one.params, vec![some(&id.to_string())]);
    let one = row_sql(&tickets(), id).unwrap();
    assert!(
        one.text
            .ends_with("o.deleted_at is null and o.container_id = $2::uuid")
    );
    assert_eq!(one.params, vec![some(&id.to_string()), some(UUID_A)]);
}

#[test]
fn many_columns_are_built_in_chunks_and_none_gives_an_empty_object() {
    let mut t = table();
    t.columns = (1..=95).map(|i| col(i, "integer")).collect();
    let e = cells_expr(&t, "r").unwrap();
    assert_eq!(e.matches("jsonb_build_object(").count(), 3);
    assert_eq!(e.matches(" || ").count(), 2);
    assert_eq!(relation_exprs(&t, "r").unwrap(), "'{}'::jsonb");
    t.columns.clear();
    assert_eq!(cells_expr(&t, "r").unwrap(), "'{}'::jsonb");
    // A relation without a target in the catalog is left out; one without a title has ''.
    let mut t = table();
    t.columns = vec![col(1, "relation"), relation(2, "row_9", None)];
    let e = relation_exprs(&t, "x").unwrap();
    assert!(!e.contains("c_1"));
    assert!(e.contains("'title', (select '' from \"row_9\" t"));
}

#[test]
fn a_catalog_with_an_invalid_identifier_builds_nothing() {
    for (table_name, column_name, target) in [
        ("row_1; drop", "c_1", "row_2"),
        ("row_1", "c\"1", "row_2"),
        ("row_1", "c_1", "Row 2"),
    ] {
        let mut t = table();
        t.pg_table = table_name.into();
        t.columns = vec![
            Column {
                pg_name: column_name.into(),
                ..col(1, "text")
            },
            relation(2, target, Some("c_20")),
        ];
        let q = query(vec![filter(Key::Col(1), "equals", Some(json!("x")), None)]);
        assert!(
            rows_sql(&t, &q, paging(&q, 0)).is_err(),
            "{table_name} {column_name} {target}"
        );
    }
}

#[test]
fn values_are_converted_by_kind() {
    // (kind, input, the text PostgreSQL casts) and the inputs that are refused.
    let ok: Vec<(&str, Value, Option<&str>)> = vec![
        ("text", json!("a b"), Some("a b")),
        ("text", json!(""), Some("")),
        ("text", json!(12), Some("12")),
        ("richtext", json!("x"), Some("x")),
        ("integer", json!(3), Some("3")),
        ("integer", json!(-3), Some("-3")),
        ("integer", json!(3.0), Some("3")),
        ("integer", json!(" 42 "), Some("42")),
        ("integer", json!(""), None),
        ("integer", json!("   "), None),
        ("numeric", json!(1.5), Some("1.5")),
        ("numeric", json!(7), Some("7")),
        ("numeric", json!(" 2.50 "), Some("2.50")),
        ("numeric", json!("-1e3"), Some("-1e3")),
        ("numeric", json!(""), None),
        ("boolean", json!(true), Some("true")),
        ("boolean", json!(false), Some("false")),
        ("date", json!("2026-02-28"), Some("2026-02-28")),
        ("date", json!(" 2026-02-28 "), Some("2026-02-28")),
        ("date", json!(""), None),
        (
            "timestamp",
            json!("2026-02-28T10:00:00Z"),
            Some("2026-02-28T10:00:00Z"),
        ),
        ("timestamp", json!(""), None),
        ("relation", json!(UUID_A), Some(UUID_A)),
        ("relation", json!(UUID_A.to_uppercase()), Some(UUID_A)),
        ("relation", json!(""), None),
    ];
    for (kind, input, want) in ok {
        assert_eq!(
            value_text(kind, &input).unwrap().as_deref(),
            want,
            "{kind} {input}"
        );
    }
    for kind in KINDS {
        assert_eq!(value_text(kind, &Value::Null).unwrap(), None);
    }
    let refused: Vec<(&str, Value)> = vec![
        ("integer", json!(3.5)),
        ("integer", json!("3.5")),
        ("integer", json!("abc")),
        ("integer", json!("99999999999999999999")),
        ("integer", json!(true)),
        ("numeric", json!("1,5")),
        ("numeric", json!("abc")),
        ("numeric", json!(false)),
        ("boolean", json!("yes")),
        ("boolean", json!(1)),
        ("date", json!(20260228)),
        ("date", json!(true)),
        ("timestamp", json!(1)),
        ("relation", json!("nope")),
        ("relation", json!(7)),
        ("text", json!(true)),
        ("text", json!(["a"])),
        ("richtext", json!(1)),
        ("unknown", json!("x")),
    ];
    for (kind, input) in refused {
        assert!(value_text(kind, &input).is_err(), "{kind} {input}");
    }
    assert_eq!(like_escape("50%_a\\"), "50\\%\\_a\\\\");
    for (kind, ty) in [
        ("integer", "bigint"),
        ("numeric", "numeric"),
        ("boolean", "boolean"),
        ("date", "date"),
        ("timestamp", "timestamptz"),
        ("relation", "uuid"),
        ("text", "text"),
        ("richtext", "text"),
    ] {
        assert_eq!(cast(kind), ty);
    }
}

fn values(v: Value) -> Map<String, Value> {
    v.as_object().unwrap().clone()
}

#[test]
fn a_cell_update_sets_typed_values_and_lists_the_relations_to_check() {
    let t = table();
    let row: Uuid = UUID_A.parse().unwrap();
    let u = update_sql(
        &t,
        row,
        &values(json!({"2": "7", "1": "", "8": UUID_A, "5": ""})),
    )
    .unwrap();
    // serde_json keeps the keys of an object sorted.
    assert_eq!(
        u.sql.text,
        "update \"row_1\" set \"c_1\" = $1::text, \"c_2\" = $2::bigint, \"c_5\" = $3::date, \"c_8\" = $4::uuid where object_id = $5::uuid"
    );
    assert_eq!(
        u.sql.params,
        vec![some(""), some("7"), None, some(UUID_A), some(UUID_A)]
    );
    assert_eq!(u.relations, vec![(8, some(UUID_A))]);
    // Clearing a relation is checked too (there is nothing to check for null).
    let u = update_sql(&t, row, &values(json!({"8": null}))).unwrap();
    assert_eq!(u.relations, vec![(8, None)]);

    let refused = [
        json!({"7": "text"}), // rich text has its editor
        json!({"99": 1}),     // not a column of this table
        json!({"name": 1}),   // columns are named by id
        json!({"2": "abc"}),
        json!({"11": "medium"}), // not one of the choices
        json!({"11": null}),
    ];
    for r in refused {
        assert!(update_sql(&t, row, &values(r.clone())).is_err(), "{r}");
    }
    assert!(update_sql(&t, row, &values(json!({"11": "high"}))).is_ok());
}

#[test]
fn a_new_row_passes_its_values_by_display_name_without_nulls() {
    let t = table();
    let (by_name, relations) = new_row_values(
        &t,
        &values(json!({"1": "Acme", "2": null, "8": UUID_A, "4": true})),
    )
    .unwrap();
    assert_eq!(
        Value::Object(by_name),
        json!({"C1": "Acme", "C4": true, "C8": UUID_A})
    );
    assert_eq!(relations, vec![(8, some(UUID_A))]);
    assert!(new_row_values(&t, &values(json!({"2": "x"}))).is_err());
    assert!(new_row_values(&t, &values(json!({"77": "x"}))).is_err());
    assert!(new_row_values(&t, &Map::new()).unwrap().0.is_empty());
}

#[test]
fn filters_and_sorts_of_a_grid_request_are_parsed() {
    assert!(parse_filters(None).unwrap().is_empty());
    assert!(parse_filters(Some("  ")).unwrap().is_empty());
    let f = parse_filters(Some(r#"[{"col":1,"op":"contains","value":"a"},{"column":"state","op":"is","value":"open","label":"Open"}]"#)).unwrap();
    assert_eq!(f.len(), 2);
    assert_eq!((f[0].col, f[0].op.as_str()), (Key::Col(1), "contains"));
    assert_eq!(
        (f[1].col, f[1].label.as_deref()),
        (Key::State, Some("Open"))
    );
    for bad in [
        "{",
        "[{\"col\":\"nope\",\"op\":\"is\"}]",
        "[1]",
        "[{\"col\":1}]",
    ] {
        assert!(
            matches!(parse_filters(Some(bad)), Err(AppError::BadRequest(_))),
            "{bad}"
        );
    }
    let deep = "[".repeat(5000);
    assert!(parse_filters(Some(&deep)).is_err());

    assert_eq!(parse_sorts(None, None, None).unwrap(), vec![]);
    assert_eq!(
        parse_sorts(None, Some(Key::Col(2)), None).unwrap(),
        vec![(Key::Col(2), true)]
    );
    assert_eq!(
        parse_sorts(None, Some(Key::Col(2)), Some("desc")).unwrap(),
        vec![(Key::Col(2), false)]
    );
    assert_eq!(
        parse_sorts(None, Some(Key::Col(2)), Some("sideways")).unwrap(),
        vec![(Key::Col(2), true)]
    );
    assert_eq!(
        parse_sorts(
            Some(r#"[{"column":2,"dir":"desc"},{"column":"created_at"}]"#),
            Some(Key::Col(1)),
            None
        )
        .unwrap(),
        vec![(Key::Col(2), false), (Key::CreatedAt, true)]
    );
    let ten = format!("[{}]", [r#"{"column":1}"#; 10].join(","));
    assert_eq!(parse_sorts(Some(&ten), None, None).unwrap().len(), 8);
    assert!(parse_sorts(Some("[{\"column\":\"x\"}]"), None, None).is_err());
}

#[test]
fn column_names_and_row_titles() {
    assert_eq!(clean_column_name("  Budget ").unwrap(), "Budget");
    assert!(clean_column_name("   ").is_err());
    assert!(clean_column_name(&"x".repeat(100)).is_ok());
    assert!(clean_column_name(&"x".repeat(101)).is_err());
    let t = table();
    let row = |cells: Value| RowData {
        id: Uuid::nil(),
        cells,
        relations: json!({}),
        meta: json!({}),
    };
    assert_eq!(row_title(&t, &row(json!({"1": "Acme", "2": 3}))), "Acme");
    assert_eq!(row_title(&t, &row(json!({"1": null}))), "");
    assert_eq!(row_title(&t, &row(json!({}))), "");
    assert!(t.can_write() && !t.can_admin() && !t.is_tickets());
    assert!(tickets().is_tickets());
    assert_eq!(t.primary().unwrap().id, 1);
}

proptest! {
    /// Arbitrary filter values never reach the SQL text: it is the same text as for any
    /// other value, and the value is found in the bind list only.
    #[test]
    fn filter_values_appear_only_in_the_bind_list(value in ".*", n in any::<i32>()) {
        let t = table();
        let texts = [(Key::Col(1), "contains"), (Key::Col(1), "equals"), (Key::Col(7), "contains"),
                     (Key::State, "is"), (Key::State, "is_not")];
        for (key, op) in texts {
            let q = query(vec![filter(key, op, Some(json!(value.clone())), None)]);
            let reference = query(vec![filter(key, op, Some(json!("reference")), None)]);
            let (sql, params) = where_sql(&t, &q).unwrap();
            prop_assert_eq!(&sql, &where_sql(&t, &reference).unwrap().0);
            prop_assert_eq!(params.len(), 1);
            let bound = params[0].clone().unwrap();
            if op == "contains" {
                prop_assert_eq!(bound, format!("%{}%", like_escape(&value)));
            } else {
                prop_assert_eq!(bound, value.clone());
            }
        }
        // The global search and numbers likewise.
        let mut q = query(vec![filter(Key::Col(2), "=", Some(json!(n)), None)]);
        q.q = Some(value.clone());
        let mut reference = query(vec![filter(Key::Col(2), "=", Some(json!(1)), None)]);
        reference.q = Some(if value.trim().is_empty() { String::new() } else { "reference".into() });
        let (sql, params) = where_sql(&t, &q).unwrap();
        prop_assert_eq!(&sql, &where_sql(&t, &reference).unwrap().0);
        prop_assert_eq!(params[0].clone(), Some(n.to_string()));
        // A value of the wrong kind is refused, never spliced in.
        let q = query(vec![filter(Key::Col(8), "is", Some(json!(value.clone())), None)]);
        if let Ok((sql, _)) = where_sql(&t, &q) {
            prop_assert!(sql.ends_with("::uuid") || sql.ends_with("is null"));
        }
    }

    /// Every identifier in the SQL comes from the catalog and matches the pattern; a
    /// catalog entry that does not match builds nothing.
    #[test]
    fn identifiers_come_from_the_catalog_only(
        names in proptest::collection::vec("[a-z_][a-z0-9_]{0,12}|[ -~]{1,8}", 4),
        search in ".{0,12}",
        asc in any::<bool>(),
    ) {
        let mut t = table();
        t.pg_table = names[0].clone();
        t.columns = vec![
            Column { pg_name: names[1].clone(), ..col(1, "text") },
            Column { pg_name: names[2].clone(), ..col(2, "integer") },
            Column { pg_name: "c_8".into(), ..relation(8, &names[3], Some("c_20")) },
        ];
        let mut q = query(vec![
            filter(Key::Col(1), "contains", Some(json!(search.clone())), None),
            filter(Key::Col(2), ">", Some(json!(1)), None),
            filter(Key::Col(8), "is", None, None),
        ]);
        q.q = Some(search);
        q.sorts = vec![(Key::Col(1), asc), (Key::Col(8), !asc), (Key::State, asc)];
        let catalog = catalog_names(&t);
        let all_valid = names.iter().all(|n| valid_identifier(n));
        let built = count_sql(&t, &q).and_then(|c| Ok((c, rows_sql(&t, &q, paging(&q, 0))?)));
        match built {
            Ok((count, rows)) => {
                prop_assert!(all_valid);
                for text in [count.text, rows.text] {
                    for id in identifiers(&text) {
                        prop_assert!(valid_identifier(&id), "{}", id);
                        prop_assert!(catalog.contains(&id), "{} is not in the catalog", id);
                    }
                }
            }
            Err(_) => prop_assert!(!all_valid),
        }
    }
}
