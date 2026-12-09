//! Unit tests of `content`.

use super::*;

fn doc(content: Value) -> Value {
    json!({ "type": "doc", "content": content })
}

#[test]
fn the_allowed_set_round_trips() {
    let id = Uuid::from_u128(7);
    let v = doc(json!([
        { "type": "paragraph", "content": [
            { "type": "text", "text": "Hello ", "marks": [{ "type": "bold" }, { "type": "italic" }] },
            { "type": "mention", "attrs": { "id": id, "label": "forged name" } },
            { "type": "hardBreak" },
            { "type": "text", "text": "site", "marks": [{ "type": "link", "attrs": { "href": "https://example.com", "onclick": "x" } }] }
        ]},
        { "type": "bulletList", "content": [
            { "type": "listItem", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "one" }] }] }
        ]},
        { "type": "orderedList", "attrs": { "start": 3 }, "content": [
            { "type": "listItem", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "three" }] }] }
        ]},
        { "type": "blockquote", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": "quoted" }] }] },
        { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [{ "type": "text", "text": "let x = 1;\nx" }] }
    ]));
    let c = parse(&v).unwrap();
    assert_eq!(c.mentions(), vec![id]);
    let names = HashMap::from([(
        id,
        Label {
            text: "ada".into(),
            facet: "user".into(),
        },
    )]);
    assert_eq!(
        c.body(&names),
        "Hello @ada site\n- one\n- three\nquoted\nlet x = 1;\nx"
    );
    // What is stored holds neither the client's label nor unknown attributes.
    let stored = c.to_json().to_string();
    assert!(!stored.contains("forged") && !stored.contains("onclick") && !stored.contains("rust"));
    assert_eq!(parse(&c.to_json()).unwrap(), c);
}

#[test]
fn anything_else_is_rejected() {
    for bad in [
        json!([{ "type": "image", "attrs": { "src": "/x" } }]),
        json!([{ "type": "heading", "content": [] }]),
        json!([{ "type": "paragraph", "content": [{ "type": "text", "text": "x", "marks": [{ "type": "underline" }] }] }]),
        json!([{ "type": "paragraph", "content": [{ "type": "text", "text": "x", "marks": [{ "type": "link", "attrs": { "href": "javascript:alert(1)" } }] }] }]),
        json!([{ "type": "paragraph", "content": [{ "type": "mention", "attrs": { "id": "nobody" } }] }]),
        json!([{ "type": "bulletList", "content": [{ "type": "paragraph" }] }]),
        json!([{ "type": "paragraph", "content": [{ "type": "text" }] }]),
    ] {
        let e = parse(&doc(bad.clone())).expect_err(&bad.to_string());
        assert_eq!(e.status(), axum::http::StatusCode::UNPROCESSABLE_ENTITY);
    }
    assert!(parse(&json!({ "type": "paragraph" })).is_err());
    assert!(parse(&json!("text")).is_err());
}

#[test]
fn size_and_blankness() {
    let long = "x".repeat(MAX_TEXT + 1);
    let v = doc(json!([{ "type": "paragraph", "content": [{ "type": "text", "text": long }] }]));
    assert!(parse(&v).is_err());
    let blank = doc(
        json!([{ "type": "paragraph" }, { "type": "paragraph", "content": [{ "type": "text", "text": "  " }] }]),
    );
    assert!(parse(&blank).unwrap().is_blank());
}
