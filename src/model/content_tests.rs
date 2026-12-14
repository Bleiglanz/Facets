//! Unit tests of `content`.

use super::*;
use axum::http::StatusCode;
use proptest::prelude::*;

fn doc(content: Value) -> Value {
    json!({ "type": "doc", "content": content })
}

fn p(inline: Value) -> Value {
    json!({ "type": "paragraph", "content": inline })
}

fn text(t: &str) -> Value {
    json!({ "type": "text", "text": t })
}

fn marked(t: &str, marks: Value) -> Value {
    json!({ "type": "text", "text": t, "marks": marks })
}

fn item(blocks: Value) -> Value {
    json!({ "type": "listItem", "content": blocks })
}

fn refused(v: Value) -> String {
    match parse(&v) {
        Err(e @ AppError::Rule(_)) => {
            assert_eq!(e.status(), StatusCode::UNPROCESSABLE_ENTITY);
            match e {
                AppError::Rule(m) => m,
                _ => unreachable!(),
            }
        }
        other => panic!("expected a refusal of {v}, got {other:?}"),
    }
}

fn person(name: &str) -> Label {
    Label {
        text: name.into(),
        facet: "user".into(),
    }
}

#[test]
fn every_allowed_node_and_mark_is_accepted_and_round_trips() {
    let id = Uuid::from_u128(7);
    let v = doc(json!([
        p(json!([
            marked("Hello ", json!([{ "type": "bold" }, { "type": "italic" }])),
            { "type": "mention", "attrs": { "id": id, "label": "forged name", "facet": "user", "mentionSuggestionChar": "@" } },
            { "type": "hardBreak" },
            marked("site", json!([{ "type": "link", "attrs": { "href": "https://example.com", "target": "_blank", "rel": "x", "class": null, "title": "t" } }])),
            marked("gone", json!([{ "type": "strike" }])),
            marked("x = 1", json!([{ "type": "code" }])),
        ])),
        { "type": "bulletList", "content": [item(json!([p(json!([text("one")]))]))] },
        { "type": "orderedList", "attrs": { "start": 3, "type": null }, "content": [item(json!([p(json!([text("three")]))]))] },
        { "type": "blockquote", "content": [p(json!([text("quoted")]))] },
        { "type": "codeBlock", "attrs": { "language": "rust" }, "content": [text("let x = 1;\nx")] },
    ]));
    let c = parse(&v).unwrap();
    assert_eq!(c.blocks.len(), 5);
    let Block::Paragraph(inl) = &c.blocks[0] else {
        panic!()
    };
    assert_eq!(
        inl[0],
        Inline::Text {
            text: "Hello ".into(),
            marks: Marks {
                bold: true,
                italic: true,
                ..Marks::default()
            }
        }
    );
    assert_eq!(inl[1], Inline::Mention(id));
    assert_eq!(inl[2], Inline::HardBreak);
    assert!(
        matches!(&inl[3], Inline::Text { marks, .. } if marks.link.as_deref() == Some("https://example.com"))
    );
    assert!(matches!(&inl[4], Inline::Text { marks, .. } if marks.strike));
    assert!(matches!(&inl[5], Inline::Text { marks, .. } if marks.code));
    assert!(matches!(&c.blocks[2], Block::OrderedList { start: 3, items } if items.len() == 1));
    assert_eq!(c.blocks[4], Block::CodeBlock("let x = 1;\nx".into()));

    // What is stored is rebuilt: neither the client's label nor any attribute it sent.
    let stored = c.to_json();
    let s = stored.to_string();
    for gone in ["forged", "rust", "_blank", "mentionSuggestionChar", "title"] {
        assert!(!s.contains(gone), "{gone}");
    }
    assert_eq!(parse(&stored).unwrap(), c);
    // For the composer, mentions carry the current name.
    let labels = HashMap::from([(id, person("ada"))]);
    let editor = c.to_editor_json(&labels);
    assert_eq!(
        editor.pointer("/content/0/content/1/attrs"),
        Some(&json!({"id": id, "label": "ada", "facet": "user"}))
    );
    assert_eq!(c.to_editor_json(&HashMap::new()), stored);
}

#[test]
fn the_empty_forms_of_nodes_are_accepted() {
    let c = parse(&doc(json!([
        p(json!([text("a")])),
        { "type": "paragraph" },
        { "type": "paragraph", "content": null },
        { "type": "codeBlock" },
        { "type": "bulletList" },
        { "type": "orderedList", "content": [] },
        p(json!([text(""), marked("b", json!(null)), { "type": "text", "text": "c", "attrs": null }])),
    ])))
    .unwrap();
    assert_eq!(c.blocks.len(), 7);
    assert_eq!(c.blocks[1], Block::Paragraph(vec![]));
    assert_eq!(c.blocks[3], Block::CodeBlock(String::new()));
    assert!(matches!(&c.blocks[5], Block::OrderedList { start: 1, items } if items.is_empty()));
    // Empty pieces of text are dropped.
    assert!(matches!(&c.blocks[6], Block::Paragraph(i) if i.len() == 2));
    assert_eq!(parse(&c.to_json()).unwrap(), c);
    // The start of a numbered list stays in a sane range.
    for (start, want) in [
        (json!(-5), 0),
        (json!(9_999_999), 1_000_000),
        (json!("7"), 1),
        (json!(2), 2),
    ] {
        let c = parse(&doc(
            json!([{ "type": "orderedList", "attrs": { "start": start } }]),
        ))
        .unwrap();
        assert!(matches!(c.blocks[0], Block::OrderedList { start, .. } if start == want));
    }
}

#[test]
fn every_other_node_mark_and_attribute_is_rejected() {
    let cases = [
        // Nodes a document may have and a message may not.
        json!([{ "type": "table", "content": [] }]),
        json!([{ "type": "image", "attrs": { "src": "/f/x" } }]),
        json!([{ "type": "heading", "attrs": { "level": 1 }, "content": [] }]),
        json!([{ "type": "horizontalRule" }]),
        json!([{ "type": "taskList", "content": [] }]),
        json!([{ "type": "embed", "attrs": { "id": "x" } }]),
        json!([{ "type": "iframe" }]),
        json!([{ "type": "script", "content": [] }]),
        // A node that is fine elsewhere, in the wrong place.
        json!([{ "type": "text", "text": "loose" }]),
        json!([{ "type": "listItem", "content": [] }]),
        json!([{ "type": "doc", "content": [] }]),
        json!([p(json!([{ "type": "paragraph" }]))]),
        json!([p(json!([{ "type": "image" }]))]),
        json!([{ "type": "bulletList", "content": [{ "type": "paragraph" }] }]),
        json!([{ "type": "codeBlock", "content": [{ "type": "hardBreak" }] }]),
        // Marks.
        json!([p(json!([marked("x", json!([{ "type": "underline" }]))]))]),
        json!([p(json!([marked("x", json!([{ "type": "highlight" }]))]))]),
        json!([p(json!([marked(
            "x",
            json!([{ "type": "textStyle", "attrs": { "color": "red" } }])
        )]))]),
        json!([p(json!([marked("x", json!([{ "type": "link" }]))]))]),
        json!([p(json!([marked(
            "x",
            json!([{ "type": "link", "attrs": { "href": 7 } }])
        )]))]),
        json!([p(json!([marked(
            "x",
            json!([{ "type": "link", "attrs": { "href": "javascript:alert(1)" } }])
        )]))]),
        json!([p(json!([marked("x", json!("bold"))]))]),
        json!([p(json!([marked("x", json!([{}]))]))]),
        // Attributes the editor does not write.
        json!([{ "type": "paragraph", "attrs": { "style": "color:red" } }]),
        json!([{ "type": "paragraph", "attrs": { "textAlign": "center" } }]),
        json!([{ "type": "paragraph", "attrs": "x" }]),
        json!([{ "type": "bulletList", "attrs": { "tight": true } }]),
        json!([{ "type": "orderedList", "attrs": { "start": 1, "onclick": "x" } }]),
        json!([{ "type": "blockquote", "attrs": { "cite": "x" } }]),
        json!([{ "type": "codeBlock", "attrs": { "language": "js", "onload": "x" } }]),
        json!([{ "type": "bulletList", "content": [{ "type": "listItem", "attrs": { "checked": true } }] }]),
        json!([p(
            json!([{ "type": "text", "text": "x", "attrs": { "id": 1 } }])
        )]),
        json!([p(
            json!([{ "type": "hardBreak", "attrs": { "class": "x" } }])
        )]),
        json!([p(
            json!([{ "type": "mention", "attrs": { "id": Uuid::nil(), "href": "/x" } }])
        )]),
        json!([p(json!([marked(
            "x",
            json!([{ "type": "bold", "attrs": { "class": "x" } }])
        )]))]),
        json!([p(json!([marked(
            "x",
            json!([{ "type": "italic", "attrs": { "a": 1 } }])
        )]))]),
        json!([p(json!([marked(
            "x",
            json!([{ "type": "strike", "attrs": { "a": 1 } }])
        )]))]),
        json!([p(json!([marked(
            "x",
            json!([{ "type": "code", "attrs": { "a": 1 } }])
        )]))]),
        json!([p(json!([marked(
            "x",
            json!([{ "type": "link", "attrs": { "href": "/x", "onclick": "x" } }])
        )]))]),
        // Broken structure.
        json!([{ "content": [] }]),
        json!([{ "type": 7 }]),
        json!([p(json!("text"))]),
        json!([p(json!([{ "type": "text" }]))]),
        json!([p(json!([{ "type": "text", "text": 5 }]))]),
        json!(["paragraph"]),
    ];
    for bad in cases {
        refused(doc(bad));
    }
    refused(json!({ "type": "paragraph" }));
    refused(json!({ "content": [] }));
    refused(json!("text"));
    refused(json!(null));
    refused(json!({ "type": "doc", "content": "x" }));
    assert!(refused(doc(json!([{ "type": "heading" }]))).contains("\"heading\" is not supported"));
    assert!(
        refused(doc(json!([p(json!([marked(
            "x",
            json!([{ "type": "underline" }])
        )]))])))
        .contains("\"underline\"")
    );
    assert!(
        refused(doc(
            json!([{ "type": "paragraph", "attrs": { "style": "x" } }])
        ))
        .contains("attribute \"style\"")
    );
}

fn nested_quotes(depth: usize) -> Value {
    let mut v = p(json!([text("deep")]));
    for _ in 0..depth {
        v = json!({ "type": "blockquote", "content": [v] });
    }
    doc(json!([v]))
}

fn nested_lists(depth: usize) -> Value {
    let mut v = p(json!([text("deep")]));
    for _ in 0..depth {
        v = json!({ "type": "bulletList", "content": [item(json!([v]))] });
    }
    doc(json!([v]))
}

#[test]
fn the_limits_of_length_depth_and_number_of_nodes() {
    // Text: characters, not bytes; code counts, a mention counts as one.
    let at = "ä".repeat(MAX_TEXT);
    assert_eq!(
        parse(&doc(json!([p(json!([text(&at)]))])))
            .unwrap()
            .text_len(),
        MAX_TEXT
    );
    let over = "x".repeat(MAX_TEXT + 1);
    assert!(refused(doc(json!([p(json!([text(&over)]))]))).contains("too long"));
    let half = "x".repeat(MAX_TEXT / 2);
    let split = doc(json!([
        p(json!([text(&half)])),
        { "type": "codeBlock", "content": [text(&half)] },
        p(json!([{ "type": "mention", "attrs": { "id": Uuid::nil() } }])),
    ]));
    assert!(refused(split).contains("too long"));
    let c = parse(&doc(json!([p(json!([text("ab"), { "type": "hardBreak" }, { "type": "mention", "attrs": { "id": Uuid::nil() } }])),
                               { "type": "blockquote", "content": [p(json!([text("cd")]))] },
                               { "type": "bulletList", "content": [item(json!([p(json!([text("e")]))]))] },
                               { "type": "codeBlock", "content": [text("fgh")] }]))).unwrap();
    assert_eq!(c.text_len(), 2 + 1 + 1 + 2 + 1 + 3);

    // Depth: quotes and list items each go one level down.
    assert!(parse(&nested_quotes(MAX_DEPTH)).is_ok());
    assert!(refused(nested_quotes(MAX_DEPTH + 1)).contains("nested too deeply"));
    assert!(parse(&nested_lists(MAX_DEPTH)).is_ok());
    assert!(refused(nested_lists(MAX_DEPTH + 1)).contains("nested too deeply"));
    // As deep as JSON from a request can be at all (the parser stops at 128 levels).
    assert!(refused(nested_quotes(60)).contains("nested too deeply"));

    // Nodes: every block, list item and inline piece counts.
    let pieces = |n: usize| {
        doc(json!([p(Value::Array(vec![
            json!({ "type": "hardBreak" });
            n
        ]))]))
    };
    assert!(parse(&pieces(MAX_NODES - 1)).is_ok());
    assert!(refused(pieces(MAX_NODES)).contains("too many parts"));
    let paragraphs = |n: usize| doc(Value::Array(vec![json!({ "type": "paragraph" }); n]));
    assert!(parse(&paragraphs(MAX_NODES)).is_ok());
    assert!(refused(paragraphs(MAX_NODES + 1)).contains("too many parts"));
    let items = |n: usize| {
        doc(json!([{ "type": "bulletList", "content": Value::Array(vec![item(json!([])); n]) }]))
    };
    assert!(parse(&items(MAX_NODES - 1)).is_ok());
    assert!(refused(items(MAX_NODES)).contains("too many parts"));
}

#[test]
fn blank_messages_and_trimmed_edges() {
    let blank =
        doc(json!([{ "type": "paragraph" }, p(json!([text("  ")])), { "type": "paragraph" }]));
    assert!(parse(&blank).unwrap().is_blank());
    assert!(parse(&doc(json!([]))).unwrap().is_blank());
    assert!(parse(&json!({ "type": "doc" })).unwrap().is_blank());
    // A mention alone is a message.
    let only = doc(json!([p(
        json!([{ "type": "mention", "attrs": { "id": Uuid::nil() } }])
    )]));
    assert!(!parse(&only).unwrap().is_blank());
    // Empty paragraphs at both ends are dropped; those in between stay.
    let c = parse(&doc(json!([{ "type": "paragraph" }, p(json!([text("a")])), { "type": "paragraph" }, p(json!([text("b")])), { "type": "paragraph" }, { "type": "paragraph" }]))).unwrap();
    assert_eq!(c.blocks.len(), 3);
    assert_eq!(c.body(&HashMap::new()), "a\n\nb");
}

#[test]
fn the_projection_to_plain_text() {
    let ada = Uuid::from_u128(1);
    let page = Uuid::from_u128(2);
    let gone = Uuid::from_u128(3);
    let names = HashMap::from([
        (ada, person("ada")),
        (
            page,
            Label {
                text: "Roadmap".into(),
                facet: "document".into(),
            },
        ),
    ]);
    let cases: Vec<(Value, &str)> = vec![
        // Paragraphs: one line each; marks leave no trace.
        (
            json!([
                p(json!([text("one")])),
                p(json!([
                    marked("two", json!([{ "type": "bold" }])),
                    text(" three")
                ]))
            ]),
            "one\ntwo three",
        ),
        // A hard break is a space.
        (
            json!([p(json!([text("a"), { "type": "hardBreak" }, text("b")]))]),
            "a b",
        ),
        // Lists: "- " on the item's first line; further blocks of an item follow plainly.
        (
            json!([{ "type": "bulletList", "content": [item(json!([p(json!([text("a")])), p(json!([text("more")]))])), item(json!([p(json!([text("b")]))]))] }]),
            "- a\nmore\n- b",
        ),
        (
            json!([{ "type": "orderedList", "attrs": { "start": 4 }, "content": [item(json!([p(json!([text("a")]))])), item(json!([p(json!([text("b")]))]))] }]),
            "- a\n- b",
        ),
        // A nested list keeps one bullet per level.
        (
            json!([{ "type": "bulletList", "content": [item(json!([p(json!([text("a")])), { "type": "bulletList", "content": [item(json!([p(json!([text("b")]))]))] }]))] }]),
            "- a\n- b",
        ),
        (
            json!([{ "type": "bulletList", "content": [item(json!([]))] }]),
            "",
        ),
        // A quote is its paragraphs; a code block is its lines.
        (
            json!([{ "type": "blockquote", "content": [p(json!([text("q1")])), p(json!([text("q2")]))] }]),
            "q1\nq2",
        ),
        (
            json!([{ "type": "codeBlock", "content": [text("let x = 1;\n\nx")] }, p(json!([text("after")]))]),
            "let x = 1;\n\nx\nafter",
        ),
        // Mentions: a person by "@name", an object as what it is (its title
        // may be restricted), an unknown target namelessly.
        (
            json!([p(
                json!([text("cc "), { "type": "mention", "attrs": { "id": ada } }, text(" see "), { "type": "mention", "attrs": { "id": page } }, text(" and "), { "type": "mention", "attrs": { "id": gone } }])
            )]),
            "cc @ada see [document] and @someone",
        ),
        // Empty lines at the end are dropped.
        (
            json!([p(json!([text("a")])), { "type": "codeBlock", "content": [text("\n\n")] }]),
            "a",
        ),
    ];
    for (content, want) in cases {
        let c = parse(&doc(content.clone())).unwrap();
        assert_eq!(c.body(&names), want, "{content}");
    }
}

#[test]
fn mentions_are_extracted_once_each_in_order() {
    let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    let m = |id: Uuid| json!({ "type": "mention", "attrs": { "id": id } });
    let content = parse(&doc(json!([
        p(json!([m(b), text(" and "), m(a), m(b)])),
        { "type": "bulletList", "content": [item(json!([p(json!([m(c)]))]))] },
        { "type": "blockquote", "content": [p(json!([m(a)]))] },
        { "type": "codeBlock", "content": [text(&a.to_string())] },
    ])))
    .unwrap();
    assert_eq!(content.mentions(), vec![b, a, c]);
    assert!(
        parse(&doc(json!([p(json!([text("@ada")]))])))
            .unwrap()
            .mentions()
            .is_empty()
    );
    // Upper case and the braced form are the same id.
    let upper = json!({ "type": "mention", "attrs": { "id": a.to_string().to_uppercase() } });
    assert_eq!(
        parse(&doc(json!([p(json!([upper]))]))).unwrap().mentions(),
        vec![a]
    );
    // A mention needs an id that is one.
    for bad in [
        json!("nobody"),
        json!(""),
        json!(7),
        json!(null),
        json!("018f0000-0000-7000-8000"),
        json!(["x"]),
        json!("' or 1=1 --"),
    ] {
        let v = doc(json!([p(
            json!([{ "type": "mention", "attrs": { "id": bad } }])
        )]));
        assert!(refused(v).contains("no valid target"));
    }
    assert!(refused(doc(json!([p(json!([{ "type": "mention" }]))]))).contains("no valid target"));
    assert!(
        person("x").person()
            && Label {
                text: "g".into(),
                facet: "group".into()
            }
            .person()
    );
    assert!(
        !Label {
            text: "d".into(),
            facet: "document".into()
        }
        .person()
    );
}

#[test]
fn link_targets_follow_the_one_rule() {
    let allowed = [
        ("https://example.com", "https://example.com"),
        ("http://example.com/a?b=1#c", "http://example.com/a?b=1#c"),
        ("HTTPS://Example.COM/Path", "HTTPS://Example.COM/Path"),
        ("hTtP://example.com", "hTtP://example.com"),
        (
            "https://user@example.com:8443/x",
            "https://user@example.com:8443/x",
        ),
        (
            "https://xn--bcher-kva.example/%20",
            "https://xn--bcher-kva.example/%20",
        ),
        (
            "https://bücher.example/straße",
            "https://bücher.example/straße",
        ),
        ("mailto:ada@example.com", "mailto:ada@example.com"),
        (
            "MAILTO:ada@example.com?subject=Hi",
            "MAILTO:ada@example.com?subject=Hi",
        ),
        // Spaces around the address are stripped.
        ("  https://example.com  ", "https://example.com"),
        (" /d/123 ", "/d/123"),
        // Paths inside the application.
        ("/", "/"),
        (
            "/d/018f0000-0000-7000-8000-00000000000a",
            "/d/018f0000-0000-7000-8000-00000000000a",
        ),
        ("/s/x?tab=tickets#top", "/s/x?tab=tickets#top"),
        ("/javascript:alert(1)", "/javascript:alert(1)"),
    ];
    for (input, want) in allowed {
        assert_eq!(link_target(input).as_deref(), Some(want), "{input:?}");
    }
    let rejected = [
        // Other schemes, in any case.
        "javascript:alert(1)",
        "JavaScript:alert(1)",
        "JAVASCRIPT:alert(1)",
        "data:text/html,<script>alert(1)</script>",
        "DATA:text/html;base64,PHNjcmlwdD4=",
        "vbscript:msgbox(1)",
        "VbScript:x",
        "file:///etc/passwd",
        "ftp://example.com",
        "tel:+491234",
        "blob:https://example.com/x",
        "about:blank",
        "ws://example.com",
        "x-custom:1",
        "https:example.com",
        "http:/example.com",
        // Whitespace and control characters before or inside the scheme.
        " javascript:alert(1)",
        "\tjavascript:alert(1)",
        "\njavascript:alert(1)",
        "\u{0}javascript:alert(1)",
        "\u{1}https://example.com",
        "java\tscript:alert(1)",
        "java\nscript:alert(1)",
        "java\rscript:alert(1)",
        "jav\u{0}ascript:alert(1)",
        "\u{a0}javascript:alert(1)",
        "\u{2028}https://example.com",
        "\u{feff}javascript:alert(1)",
        "https://exa\tmple.com",
        "https://example.com/a b",
        "\thttps://example.com",
        "https://example.com\n",
        // Leaving the application through a path.
        "//evil.example",
        "///evil.example",
        "/\\evil.example",
        "\\\\evil.example",
        "/path\\x",
        " //evil.example",
        // Relative paths and bare words.
        "d/123",
        "./d/123",
        "../d/123",
        "?x=1",
        "#top",
        "example.com",
        "www.example.com/x",
        // Nothing to go to.
        "",
        "   ",
        "https://",
        "http:///x",
        "https://?x",
        "mailto:",
    ];
    for input in rejected {
        assert_eq!(link_target(input), None, "{input:?}");
    }
    // Length: bytes of the address.
    let long = format!("https://example.com/{}", "a".repeat(MAX_HREF - 20));
    assert_eq!(long.len(), MAX_HREF);
    assert!(link_target(&long).is_some());
    assert!(link_target(&format!("{long}a")).is_none());

    // The validator applies the rule to every link of a message.
    let link = |href: &str| {
        doc(json!([p(json!([marked(
            "x",
            json!([{ "type": "link", "attrs": { "href": href } }])
        )]))]))
    };
    for (input, want) in allowed {
        let c = parse(&link(input)).unwrap();
        assert!(
            matches!(&c.blocks[0], Block::Paragraph(i) if matches!(&i[0], Inline::Text { marks, .. } if marks.link.as_deref() == Some(want))),
            "{input:?}"
        );
    }
    for input in rejected {
        assert!(refused(link(input)).contains("link"), "{input:?}");
    }
}

proptest! {
    /// Whatever string a link carries, what the rule lets through starts with one of the
    /// four allowed beginnings and holds no control character, whitespace or backslash.
    #[test]
    fn whatever_the_rule_lets_through_is_one_of_the_allowed_forms(href in "\\PC{0,40}|[ -~\\t\\n\\r\\x00]{0,40}|(javascript|data|vbscript|https|http|mailto|JAVASCRIPT|Http)[:/\\\\ \\t]{0,4}[ -~]{0,20}") {
        if let Some(target) = link_target(&href) {
            let lower = target.to_ascii_lowercase();
            prop_assert!(
                lower.starts_with("https://") || lower.starts_with("http://") || lower.starts_with("mailto:")
                    || (target.starts_with('/') && !target.starts_with("//")),
                "{:?}", target
            );
            prop_assert!(!target.chars().any(|c| c.is_control() || c.is_whitespace() || c == '\\'));
            prop_assert_eq!(link_target(&target), Some(target.clone()));
        }
    }

    /// Any text survives validation, storage and projection unchanged.
    #[test]
    fn text_round_trips_through_the_stored_form(lines in proptest::collection::vec("[^\\n]{0,40}", 1..6)) {
        let content = doc(Value::Array(lines.iter().map(|l| p(json!([text(l)]))).collect()));
        let c = parse(&content).unwrap();
        let again = parse(&c.to_json()).unwrap();
        prop_assert_eq!(&again, &c);
        let body = c.body(&HashMap::new());
        // Empty paragraphs at the edges are not content.
        let mut want: Vec<&str> = lines.iter().map(String::as_str).collect();
        while want.first().is_some_and(|l| l.is_empty()) { want.remove(0); }
        while want.last().is_some_and(|l| l.trim().is_empty()) { want.pop(); }
        prop_assert_eq!(body, want.join("\n"));
    }
}
