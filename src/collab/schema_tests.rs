use super::*;
use crate::collab::doc;
use yrs::XmlFragment;
use yrs::types::xml::{XmlElementPrelim, XmlTextPrelim};

fn any(v: impl Into<Any>) -> Out {
    Out::Any(v.into())
}

fn link(pairs: &[(&str, Any)]) -> Any {
    Any::Map(Arc::new(
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.clone()))
            .collect(),
    ))
}

/// A document with one paragraph holding `text`; returns the paragraph and its text.
fn one_paragraph(text: &str) -> (Doc, XmlElementRef, XmlTextRef) {
    let d = Doc::new();
    let root = doc::fragment(&d);
    let (p, t) = {
        let mut txn = d.transact_mut();
        let p = root.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        let t = p.push_back(&mut txn, XmlTextPrelim::new(text));
        (p, t)
    };
    (d, p, t)
}

#[test]
fn the_node_types_of_the_editor_are_known_and_nothing_else() {
    for tag in [
        "paragraph",
        "heading",
        "blockquote",
        "bulletList",
        "orderedList",
        "listItem",
        "taskList",
        "taskItem",
        "codeBlock",
        "horizontalRule",
        "hardBreak",
        "image",
        "mention",
        "embeddedView",
    ] {
        assert!(known_node(tag), "{tag}");
    }
    for tag in [
        "script",
        "iframe",
        "style",
        "img",
        "a",
        "doc",
        "text",
        "",
        "Paragraph",
    ] {
        assert!(!known_node(tag), "{tag}");
    }
}

#[test]
fn attributes_are_those_of_the_node_type_with_values_it_can_hold() {
    let id = "018f3b1c-7a3e-7c11-9a55-0123456789ab";
    let ok: &[(&str, &str, Out)] = &[
        ("heading", "level", any(1.0)),
        ("heading", "level", any(3i64)),
        ("orderedList", "start", any(7.0)),
        ("orderedList", "type", any(Any::Null)),
        ("orderedList", "type", any("a")),
        ("taskItem", "checked", any(true)),
        ("codeBlock", "language", any(Any::Null)),
        ("codeBlock", "language", any("c++")),
        ("image", "src", any(format!("/f/{id}"))),
        ("image", "alt", any("A picture")),
        ("image", "title", any(Any::Null)),
        ("image", "width", any(640.0)),
        ("mention", "id", any(id)),
        ("embeddedView", "id", any(id)),
        ("embeddedView", "id", any(Any::Null)),
    ];
    for (tag, key, value) in ok {
        assert!(attribute_ok(tag, key, value), "{tag}.{key} = {value:?}");
    }
    let refused: &[(&str, &str, Out)] = &[
        ("heading", "level", any(4.0)),
        ("heading", "level", any("1")),
        ("heading", "onclick", any("x")),
        ("paragraph", "style", any("color:red")),
        ("paragraph", "class", any("btn")),
        ("orderedList", "start", any(1.5)),
        ("orderedList", "start", any(-1.0)),
        ("orderedList", "type", any("javascript")),
        ("taskItem", "checked", any("true")),
        ("codeBlock", "language", any("x\" onload=\"y")),
        ("codeBlock", "language", any("l".repeat(41))),
        ("image", "src", any("https://example.com/x.png")),
        ("image", "src", any(format!("/f/{id}/../../etc"))),
        ("image", "src", any(format!("/f/{}", id.to_uppercase()))),
        ("image", "src", any("data:image/png;base64,AAAA")),
        ("image", "alt", any("a".repeat(1001))),
        ("image", "width", any("100%")),
        ("image", "onerror", any("x")),
        ("mention", "id", any("../../f/x")),
        ("mention", "label", any("system (administrator)")),
        ("embeddedView", "id", any(format!("../../f/{id}"))),
        ("embeddedView", "id", any(5.0)),
        ("blockquote", "cite", any("x")),
    ];
    for (tag, key, value) in refused {
        assert!(!attribute_ok(tag, key, value), "{tag}.{key} = {value:?}");
    }
}

#[test]
fn marks_are_the_editors_and_a_link_keeps_only_its_address() {
    let empty = Any::Map(Arc::new(HashMap::new()));
    for key in ["bold", "italic", "strike", "code"] {
        assert!(mark_ok(key, &empty), "{key}");
    }
    for key in [
        "underline",
        "textStyle",
        "highlight",
        "style",
        "ychange",
        "",
    ] {
        assert!(!mark_ok(key, &empty), "{key}");
    }
    let href = Any::from("https://example.com/a");
    assert!(mark_ok("link", &link(&[("href", href.clone())])));
    assert!(mark_ok(
        "link",
        &link(&[
            ("href", href.clone()),
            ("target", Any::from("_blank")),
            ("rel", Any::from("noopener noreferrer nofollow")),
            ("class", Any::Null),
            ("title", Any::Null),
        ])
    ));
    assert!(mark_ok("link", &link(&[("href", Any::from("/d/abc"))])));
    assert!(mark_ok(
        "link",
        &link(&[("href", Any::from("mailto:a@example.com"))])
    ));
    let refused = [
        link(&[]),
        link(&[("href", Any::Null)]),
        link(&[("href", Any::from("javascript:alert(1)"))]),
        link(&[("href", Any::from("data:text/html,x"))]),
        link(&[("href", Any::from(" https://example.com"))]),
        link(&[("href", Any::from("//example.com"))]),
        link(&[("href", href.clone()), ("target", Any::from("_top"))]),
        link(&[("href", href.clone()), ("rel", Any::from("opener"))]),
        link(&[("href", href.clone()), ("rel", Any::from(""))]),
        link(&[
            ("href", href.clone()),
            ("class", Any::from("btn btn--primary")),
        ]),
        link(&[("href", href.clone()), ("onclick", Any::from("x"))]),
        link(&[
            ("href", href.clone()),
            ("title", Any::from("t".repeat(1001))),
        ]),
        Any::from("https://example.com"),
        Any::Null,
    ];
    for value in &refused {
        assert!(!mark_ok("link", value), "{value:?}");
    }
}

#[test]
fn a_document_of_the_editor_is_left_alone() {
    let d = Doc::new();
    doc::fill_from_text(&d, "One\n\nThree");
    let root = doc::fragment(&d);
    {
        let mut txn = d.transact_mut();
        let h = root.push_back(&mut txn, XmlElementPrelim::empty("heading"));
        h.insert_attribute(&mut txn, "level", Any::from(2.0));
        let t = h.push_back(&mut txn, XmlTextPrelim::new("Title here"));
        let bold: Attrs =
            HashMap::from([(Arc::<str>::from("bold"), Any::Map(Arc::new(HashMap::new())))]);
        t.format(&mut txn, 0, 5, bold);
        let href: Attrs = HashMap::from([(
            Arc::<str>::from("link"),
            link(&[
                ("href", Any::from("https://example.com")),
                ("target", Any::from("_blank")),
            ]),
        )]);
        t.format(&mut txn, 6, 4, href);
        let list = root.push_back(&mut txn, XmlElementPrelim::empty("taskList"));
        let item = list.push_back(&mut txn, XmlElementPrelim::empty("taskItem"));
        item.insert_attribute(&mut txn, "checked", Any::from(true));
        item.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
        let m = root.push_back(&mut txn, XmlElementPrelim::empty("embeddedView"));
        m.insert_attribute(
            &mut txn,
            "id",
            Any::from("018f3b1c-7a3e-7c11-9a55-0123456789ab"),
        );
    }
    let before = doc::encode(&d);
    assert!(valid(&d));
    assert!(!repair(&d));
    assert_eq!(doc::encode(&d), before, "a valid document is not touched");
}

#[test]
fn unknown_elements_go_with_everything_inside_them() {
    let (d, p, _) = one_paragraph("kept");
    let root = doc::fragment(&d);
    {
        let mut txn = d.transact_mut();
        let s = root.push_front(&mut txn, XmlElementPrelim::empty("script"));
        s.push_back(&mut txn, XmlTextPrelim::new("alert(1)"));
        let frame = p.push_back(&mut txn, XmlElementPrelim::empty("iframe"));
        frame.insert_attribute(&mut txn, "src", Any::from("https://example.com"));
        root.push_back(&mut txn, XmlElementPrelim::empty("style"));
        let quote = root.push_back(&mut txn, XmlElementPrelim::empty("blockquote"));
        let inner = quote.push_back(&mut txn, XmlElementPrelim::empty("object"));
        inner.push_back(&mut txn, XmlElementPrelim::empty("paragraph"));
    }
    assert!(!valid(&d));
    assert!(repair(&d));
    assert!(valid(&d));
    let txn = d.transact();
    let tags: Vec<String> = root
        .children(&txn)
        .filter_map(|c| match c {
            XmlOut::Element(e) => Some(e.tag().to_string()),
            _ => None,
        })
        .collect();
    assert_eq!(tags, ["paragraph", "blockquote"]);
    drop(txn);
    assert_eq!(doc::projection(&d), "kept");
    assert!(!repair(&d), "nothing is left to remove");
}

#[test]
fn foreign_attributes_and_values_are_removed_and_the_node_stays() {
    let (d, p, _) = one_paragraph("text");
    let root = doc::fragment(&d);
    let (h, e) = {
        let mut txn = d.transact_mut();
        p.insert_attribute(&mut txn, "style", Any::from("position:fixed"));
        let h = root.push_back(&mut txn, XmlElementPrelim::empty("heading"));
        h.insert_attribute(&mut txn, "level", Any::from(9.0));
        h.insert_attribute(&mut txn, "onclick", Any::from("x"));
        let e = root.push_back(&mut txn, XmlElementPrelim::empty("embeddedView"));
        e.insert_attribute(
            &mut txn,
            "id",
            Any::from("../../f/018f3b1c-7a3e-7c11-9a55-0123456789ab"),
        );
        (h, e)
    };
    assert!(repair(&d));
    let txn = d.transact();
    assert_eq!(p.attributes(&txn).count(), 0);
    assert_eq!(h.attributes(&txn).count(), 0);
    assert_eq!(e.attributes(&txn).count(), 0);
    assert_eq!(root.len(&txn), 3, "the nodes themselves stay");
    drop(txn);
    assert!(valid(&d));
}

#[test]
fn foreign_formats_are_cleared_and_the_text_stays() {
    let (d, _, t) = one_paragraph("click here now");
    {
        let mut txn = d.transact_mut();
        let bad: Attrs = HashMap::from([(
            Arc::<str>::from("link"),
            link(&[
                ("href", Any::from("https://example.com")),
                ("rel", Any::from("opener")),
                ("class", Any::from("btn btn--primary")),
            ]),
        )]);
        t.format(&mut txn, 0, 5, bad);
        let script: Attrs = HashMap::from([(
            Arc::<str>::from("link"),
            link(&[("href", Any::from("javascript:alert(1)"))]),
        )]);
        t.format(&mut txn, 6, 4, script);
        let good: Attrs =
            HashMap::from([(Arc::<str>::from("bold"), Any::Map(Arc::new(HashMap::new())))]);
        t.format(&mut txn, 11, 3, good);
        let unknown: Attrs =
            HashMap::from([(Arc::<str>::from("textStyle"), Any::from("color:red"))]);
        t.format(&mut txn, 0, 14, unknown);
    }
    assert!(!valid(&d));
    assert!(repair(&d));
    assert!(valid(&d));
    let txn = d.transact();
    let formats: Vec<(String, Vec<String>)> = t
        .diff(&txn, YChange::identity)
        .into_iter()
        .map(|c| {
            let mut keys: Vec<String> = c
                .attributes
                .map(|a| a.keys().map(|k| k.to_string()).collect())
                .unwrap_or_default();
            keys.sort();
            (c.insert.to_string(&txn), keys)
        })
        .collect();
    assert_eq!(
        formats,
        [
            ("click here ".to_string(), vec![]),
            ("now".to_string(), vec!["bold".to_string()])
        ]
    );
}

#[test]
fn text_with_characters_of_several_bytes_keeps_its_positions() {
    let (d, _, t) = one_paragraph("Grüße 🙂 gut");
    {
        let mut txn = d.transact_mut();
        let len = "Grüße 🙂 gut".len() as u32;
        let bad: Attrs = HashMap::from([(Arc::<str>::from("highlight"), Any::from("yellow"))]);
        t.format(&mut txn, 0, len, bad);
    }
    assert!(repair(&d));
    assert!(valid(&d));
    assert_eq!(doc::projection(&d), "Grüße 🙂 gut");
}

#[test]
fn things_inside_a_text_that_are_no_text_are_removed() {
    let (d, _, t) = one_paragraph("ab");
    {
        let mut txn = d.transact_mut();
        t.insert_embed(&mut txn, 1, Any::from(5.0));
        t.insert_attribute(&mut txn, "class", Any::from("x"));
    }
    assert!(!valid(&d));
    assert!(repair(&d));
    assert!(valid(&d));
    assert_eq!(doc::projection(&d), "ab");
    assert_eq!(t.attributes(&d.transact()).count(), 0);
}

#[test]
fn a_text_with_an_embedded_string_goes_as_a_whole() {
    // An embedded string reads like text but is one position long: formats behind it
    // could not be found where they are.
    let (d, p, t) = one_paragraph("ab");
    {
        let mut txn = d.transact_mut();
        t.insert_embed(&mut txn, 1, Any::from("an embed"));
        let bad: Attrs = HashMap::from([(Arc::<str>::from("textStyle"), Any::from("x"))]);
        t.format(&mut txn, 2, 1, bad);
    }
    assert!(!valid(&d));
    assert!(repair(&d));
    assert!(valid(&d));
    assert_eq!(p.len(&d.transact()), 0, "the paragraph stays, empty");
}
