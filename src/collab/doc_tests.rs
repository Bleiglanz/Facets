//! Unit tests of `doc`.

use super::*;
use proptest::prelude::*;
use uuid::Uuid;
use yrs::XmlElementRef;
use yrs::types::xml::XmlTextRef;

/// A node of a test document: an element with attributes and children, or text.
enum N {
    El(&'static str, Vec<(&'static str, String)>, Vec<N>),
    Text(&'static str),
}

fn el(tag: &'static str, children: Vec<N>) -> N {
    N::El(tag, vec![], children)
}

fn with_id(tag: &'static str, id: &str) -> N {
    N::El(tag, vec![("id", id.to_string())], vec![])
}

fn p(text: &'static str) -> N {
    el("paragraph", vec![N::Text(text)])
}

fn add(txn: &mut yrs::TransactionMut, parent: &XmlElementRef, node: &N) {
    match node {
        N::Text(t) => {
            let _: XmlTextRef = parent.push_back(txn, XmlTextPrelim::new(*t));
        }
        N::El(tag, attrs, children) => {
            let e = parent.push_back(txn, XmlElementPrelim::empty(*tag));
            for (k, v) in attrs {
                e.insert_attribute(txn, *k, v.clone());
            }
            for c in children {
                add(txn, &e, c);
            }
        }
    }
}

fn build(nodes: Vec<N>) -> Doc {
    let doc = Doc::new();
    let frag = fragment(&doc);
    {
        let mut txn = doc.transact_mut();
        for n in &nodes {
            match n {
                N::Text(t) => {
                    let _: XmlTextRef = frag.push_back(&mut txn, XmlTextPrelim::new(*t));
                }
                N::El(tag, attrs, children) => {
                    let e = frag.push_back(&mut txn, XmlElementPrelim::empty(*tag));
                    for (k, v) in attrs {
                        e.insert_attribute(&mut txn, *k, v.clone());
                    }
                    for c in children {
                        add(&mut txn, &e, c);
                    }
                }
            }
        }
    }
    doc
}

fn item(children: Vec<N>) -> N {
    el("listItem", children)
}

#[test]
fn blocks_become_lines() {
    let cases: Vec<(Vec<N>, &str)> = vec![
        (vec![], ""),
        (vec![p("one"), p("two")], "one\ntwo"),
        // Headings are lines like paragraphs; empty blocks are empty lines.
        (
            vec![
                el("heading", vec![N::Text("Title")]),
                el("paragraph", vec![]),
                p("text"),
            ],
            "Title\n\ntext",
        ),
        // Marks are attributes of the text, so several pieces are one line; a hard break
        // is a space.
        (
            vec![el(
                "paragraph",
                vec![
                    N::Text("a"),
                    N::Text("b"),
                    el("hardBreak", vec![]),
                    N::Text("c"),
                ],
            )],
            "ab c",
        ),
        // A quote is its blocks.
        (
            vec![el("blockquote", vec![p("q1"), p("q2")]), p("after")],
            "q1\nq2\nafter",
        ),
        // A divider has no text.
        (vec![p("a"), el("horizontalRule", vec![]), p("b")], "a\nb"),
        // Text directly in the fragment is kept; empty text is not a line.
        (vec![N::Text("bare"), N::Text(""), p("x")], "bare\nx"),
        // Empty lines at the end are dropped, those in between stay.
        (
            vec![
                p("a"),
                el("paragraph", vec![]),
                p("b"),
                el("paragraph", vec![]),
                el("paragraph", vec![]),
            ],
            "a\n\nb",
        ),
        // A table: one line per cell's block.
        (
            vec![el(
                "table",
                vec![el(
                    "tableRow",
                    vec![
                        el("tableCell", vec![p("c1")]),
                        el("tableCell", vec![p("c2")]),
                    ],
                )],
            )],
            "c1\nc2",
        ),
    ];
    for (i, (nodes, want)) in cases.into_iter().enumerate() {
        assert_eq!(projection(&build(nodes)), want, "case {i}");
    }
}

#[test]
fn lists_nest_and_task_items_are_list_entries() {
    let cases: Vec<(Vec<N>, &str)> = vec![
        (
            vec![el(
                "bulletList",
                vec![item(vec![p("a")]), item(vec![p("b")])],
            )],
            "- a\n- b",
        ),
        (
            vec![el(
                "orderedList",
                vec![item(vec![p("a")]), item(vec![p("b")])],
            )],
            "- a\n- b",
        ),
        // The first block of an item carries the bullet; further blocks are plain lines.
        (
            vec![el("bulletList", vec![item(vec![p("a"), p("more")])])],
            "- a\nmore",
        ),
        // A nested list brings its own bullets.
        (
            vec![el(
                "bulletList",
                vec![
                    item(vec![
                        p("a"),
                        el(
                            "bulletList",
                            vec![
                                item(vec![p("a1")]),
                                item(vec![
                                    p("a2"),
                                    el("orderedList", vec![item(vec![p("deep")])]),
                                ]),
                            ],
                        ),
                    ]),
                    item(vec![p("b")]),
                ],
            )],
            "- a\n- a1\n- a2\n- deep\n- b",
        ),
        // To-do items, checked or not.
        (
            vec![el(
                "taskList",
                vec![
                    N::El(
                        "taskItem",
                        vec![("checked", "true".into())],
                        vec![p("done")],
                    ),
                    N::El(
                        "taskItem",
                        vec![("checked", "false".into())],
                        vec![p("open")],
                    ),
                ],
            )],
            "- done\n- open",
        ),
        // An empty item and an item that starts with a list.
        (
            vec![el(
                "bulletList",
                vec![item(vec![el("paragraph", vec![])]), item(vec![p("x")])],
            )],
            "- \n- x",
        ),
        (
            vec![el(
                "bulletList",
                vec![item(vec![el("bulletList", vec![item(vec![p("inner")])])])],
            )],
            "- inner",
        ),
        // A heading or a code block as an item's first block.
        (
            vec![el(
                "bulletList",
                vec![
                    item(vec![el("heading", vec![N::Text("H")])]),
                    item(vec![el("codeBlock", vec![N::Text("x\ny")])]),
                ],
            )],
            "- H\n- x\ny",
        ),
        // A quote inside an item is not the item's first text block.
        (
            vec![el(
                "bulletList",
                vec![item(vec![el("blockquote", vec![p("q")])])],
            )],
            "q",
        ),
    ];
    for (i, (nodes, want)) in cases.into_iter().enumerate() {
        assert_eq!(projection(&build(nodes)), want, "case {i}");
    }
}

#[test]
fn a_code_block_is_one_line_per_line_of_code() {
    assert_eq!(
        projection(&build(vec![
            el("codeBlock", vec![N::Text("let x = 1;\n\n  x")]),
            p("after")
        ])),
        "let x = 1;\n\n  x\nafter"
    );
    assert_eq!(projection(&build(vec![el("codeBlock", vec![])])), "");
    assert_eq!(
        projection(&build(vec![p("a"), el("codeBlock", vec![N::Text("x\n")])])),
        "a\nx"
    );
}

#[test]
fn embedded_views_images_and_mentions_leave_no_text() {
    // An embedded view and an image are blocks without text of their own: where they
    // stand, the projection has nothing, and the text around them is kept. A mention's
    // name is looked up for each reader, so it is not in the text either.
    let id = Uuid::from_u128(1).to_string();
    let doc = build(vec![
        p("before"),
        with_id("embeddedView", &id),
        N::El(
            "image",
            vec![("src", "/f/1/raw".into()), ("alt", "a diagram".into())],
            vec![],
        ),
        p("after"),
        el(
            "paragraph",
            vec![N::Text("cc "), with_id("mention", &id), N::Text(" please")],
        ),
    ]);
    assert_eq!(projection(&doc), "before\nafter\ncc  please");
    assert_eq!(
        projection(&build(vec![
            with_id("embeddedView", &id),
            with_id("image", &id)
        ])),
        ""
    );
}

#[test]
fn mentions_and_embeds_are_extracted_once_each_in_order() {
    let (a, b, c) = (Uuid::from_u128(1), Uuid::from_u128(2), Uuid::from_u128(3));
    let doc = build(vec![
        el(
            "paragraph",
            vec![
                with_id("mention", &b.to_string()),
                with_id("mention", &a.to_string()),
                with_id("mention", &b.to_string()),
                with_id("mention", "not an id"),
                with_id("mention", ""),
                el("mention", vec![]),
            ],
        ),
        with_id("embeddedView", &c.to_string()),
        with_id("embeddedView", "' or 1=1 --"),
        el("embeddedView", vec![]),
        el(
            "bulletList",
            vec![item(vec![
                el("paragraph", vec![with_id("mention", &c.to_string())]),
                with_id("embeddedView", &a.to_string()),
            ])],
        ),
        el("blockquote", vec![with_id("embeddedView", &c.to_string())]),
        // Other nodes with an id are neither.
        with_id("image", &a.to_string()),
        with_id("paragraph", &b.to_string()),
        N::Text("loose text"),
    ]);
    assert_eq!(references(&doc), (vec![b, a, c], vec![c, a]));
    assert_eq!(references(&Doc::new()), (vec![], vec![]));
    // An upper-case id is the same id.
    let doc = build(vec![el(
        "paragraph",
        vec![with_id("mention", &a.to_string().to_uppercase())],
    )]);
    assert_eq!(references(&doc).0, vec![a]);
}

#[test]
fn initial_content_is_one_paragraph_per_line() {
    let cases = [
        ("First line\n\nThird line", "First line\n\nThird line", 3),
        ("one", "one", 1),
        ("", "", 1),
        // Line ends of either kind; the final line break is not a line.
        ("a\r\nb\r\n", "a\nb", 2),
        ("a\n\n\n", "a", 1),
        ("\n\nlead", "\n\nlead", 3),
        ("  indented  \n\ttab", "  indented  \n\ttab", 2),
        (
            "- not a list\n# not a heading",
            "- not a list\n# not a heading",
            2,
        ),
    ];
    for (input, want, blocks) in cases {
        let doc = Doc::new();
        fill_from_text(&doc, input);
        assert_eq!(projection(&doc), want, "{input:?}");
        // The fragment first: looking it up takes the document's write lock.
        let frag = fragment(&doc);
        let txn = doc.transact();
        assert_eq!(frag.len(&txn), blocks, "{input:?}");
        for child in frag.children(&txn) {
            assert!(matches!(child, XmlOut::Element(e) if e.tag().as_ref() == "paragraph"));
        }
    }
}

#[test]
fn a_document_survives_storage() {
    let doc = build(vec![
        p("a"),
        el("bulletList", vec![item(vec![p("b")])]),
        with_id("embeddedView", &Uuid::from_u128(9).to_string()),
    ]);
    let again = load(&encode(&doc)).unwrap();
    assert_eq!(projection(&again), "a\n- b");
    assert_eq!(references(&again), references(&doc));
    assert_eq!(encode(&again), encode(&doc));
    // An empty state is an empty document; bytes that are no update are an error.
    assert_eq!(projection(&load(&encode(&Doc::new())).unwrap()), "");
    for bad in [
        &b"not an update"[..],
        &[],
        &[0xff; 40],
        &[1, 1, 200, 200, 200],
    ] {
        assert!(load(bad).is_err(), "{bad:?}");
    }
}

proptest! {
    /// For text whose lines end in "\n" and that does not end in empty lines, the
    /// projection of the built document is the text.
    #[test]
    fn the_projection_of_built_content_equals_the_input(lines in proptest::collection::vec("[^\\n\\r]{0,30}", 1..8)) {
        let mut lines = lines;
        while lines.len() > 1 && lines.last().is_some_and(String::is_empty) {
            lines.pop();
        }
        let input = lines.join("\n");
        let doc = Doc::new();
        fill_from_text(&doc, &input);
        prop_assert_eq!(projection(&doc), input.clone());
        let frag = fragment(&doc);
        prop_assert_eq!(frag.len(&doc.transact()) as usize, lines.len());
        let stored = load(&encode(&doc)).unwrap();
        prop_assert_eq!(projection(&stored), input);
    }

    /// Bytes from anywhere never panic the loader.
    #[test]
    fn arbitrary_bytes_load_or_fail_cleanly(bytes in proptest::collection::vec(any::<u8>(), 0..200)) {
        if let Ok(doc) = load(&bytes) {
            let _ = projection(&doc);
            let _ = references(&doc);
        }
    }
}
