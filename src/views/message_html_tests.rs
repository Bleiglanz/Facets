//! Unit tests of `message_html`.

use super::*;
use proptest::prelude::*;
use serde_json::json;

/// What the renderer may write: its own fixed set of elements, each with its attributes.
/// The shapes inside an icon are drawings and carry only geometry.
const ELEMENTS: [(&str, &[&str]); 14] = [
    ("p", &[]),
    ("ul", &[]),
    ("ol", &["start"]),
    ("li", &[]),
    ("blockquote", &[]),
    ("pre", &[]),
    ("code", &[]),
    ("strong", &[]),
    ("em", &[]),
    ("s", &[]),
    ("br", &[]),
    ("a", &["href", "rel", "target", "class", "data-ref"]),
    ("span", &["class", "data-mention", "data-ref"]),
    (
        "svg",
        &[
            "class",
            "xmlns",
            "viewBox",
            "fill",
            "stroke",
            "stroke-width",
            "stroke-linecap",
            "stroke-linejoin",
            "aria-hidden",
            "focusable",
        ],
    ),
];
const SHAPES: [&str; 7] = [
    "path", "circle", "rect", "line", "polyline", "polygon", "ellipse",
];
const GEOMETRY: [&str; 15] = [
    "d", "cx", "cy", "r", "x", "y", "x1", "y1", "x2", "y2", "width", "height", "rx", "ry", "points",
];

#[derive(Debug, PartialEq)]
enum Node {
    Open(String, Vec<(String, String)>),
    Close(String),
    Text(String),
}

fn unescape(s: &str) -> String {
    let mut out = String::new();
    let mut rest = s;
    while let Some(i) = rest.find('&') {
        out.push_str(&rest[..i]);
        let end = rest[i..].find(';').expect("an entity ends with ;") + i;
        out.push(match &rest[i + 1..end] {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "quot" => '"',
            "#39" => '\'',
            other => panic!("unexpected entity &{other};"),
        });
        rest = &rest[end + 1..];
    }
    out.push_str(rest);
    out
}

/// A strict parser for what the renderer writes. Anything it does not understand (a stray
/// `<`, an unquoted attribute, an unknown entity) fails the test.
fn parse_html(html: &str) -> Vec<Node> {
    let mut out = Vec::new();
    let mut rest = html;
    while !rest.is_empty() {
        if let Some(tag) = rest.strip_prefix("</") {
            let end = tag.find('>').expect("a closing tag ends");
            out.push(Node::Close(tag[..end].to_string()));
            rest = &tag[end + 1..];
        } else if let Some(tag) = rest.strip_prefix('<') {
            let name_end = tag
                .find(|c: char| !(c.is_ascii_alphanumeric()))
                .expect("a tag ends");
            let name = tag[..name_end].to_string();
            assert!(!name.is_empty(), "a stray < in {html}");
            let mut attrs = Vec::new();
            let mut t = &tag[name_end..];
            loop {
                t = t.trim_start_matches(' ');
                if let Some(r) = t.strip_prefix("/>") {
                    out.push(Node::Open(name.clone(), std::mem::take(&mut attrs)));
                    out.push(Node::Close(name.clone()));
                    t = r;
                    break;
                }
                if let Some(r) = t.strip_prefix('>') {
                    out.push(Node::Open(name.clone(), std::mem::take(&mut attrs)));
                    t = r;
                    break;
                }
                let eq = t.find("=\"").expect("attributes are quoted");
                let key = &t[..eq];
                assert!(
                    key.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'),
                    "attribute name {key:?}"
                );
                let v = &t[eq + 2..];
                let close = v.find('"').expect("an attribute value ends");
                attrs.push((key.to_string(), unescape(&v[..close])));
                t = &v[close + 1..];
            }
            rest = t;
        } else {
            let end = rest.find('<').unwrap_or(rest.len());
            out.push(Node::Text(unescape(&rest[..end])));
            rest = &rest[end..];
        }
    }
    out
}

/// Checks every element and attribute against the fixed set and that tags nest properly;
/// returns the text outside of icons.
fn check(html: &str) -> String {
    let mut open: Vec<String> = Vec::new();
    let mut text = String::new();
    for node in parse_html(html) {
        match node {
            Node::Open(name, attrs) => {
                let in_icon = open.iter().any(|o| o == "svg");
                if in_icon {
                    assert!(SHAPES.contains(&name.as_str()), "<{name}> inside an icon");
                    for (k, _) in &attrs {
                        assert!(GEOMETRY.contains(&k.as_str()), "{k} on <{name}>");
                    }
                } else {
                    let allowed = ELEMENTS
                        .iter()
                        .find(|(n, _)| *n == name)
                        .unwrap_or_else(|| {
                            panic!("<{name}> is not an element of the renderer: {html}")
                        })
                        .1;
                    for (k, v) in &attrs {
                        assert!(allowed.contains(&k.as_str()), "{k} on <{name}>: {html}");
                        if k == "href" {
                            assert_eq!(
                                content::link_target(v).as_deref(),
                                Some(v.as_str()),
                                "{v:?}"
                            );
                        }
                    }
                }
                if name != "br" {
                    open.push(name);
                }
            }
            Node::Close(name) => {
                assert_eq!(open.pop().as_deref(), Some(name.as_str()), "{html}");
            }
            Node::Text(t) => {
                if !open.iter().any(|o| o == "svg") {
                    text.push_str(&t);
                }
            }
        }
    }
    assert!(open.is_empty(), "unclosed {open:?}");
    text
}

fn doc(content: serde_json::Value) -> serde_json::Value {
    json!({ "type": "doc", "content": content })
}

fn render(content: serde_json::Value, refs: &Refs) -> String {
    rich(&doc(content), "fallback", refs).into_string()
}

fn target(id: Uuid, facet: &str, title: &str, url: Option<&str>) -> (Uuid, Ref) {
    (
        id,
        Ref {
            id,
            facet: facet.into(),
            title: title.into(),
            url: url.map(str::to_string),
        },
    )
}

#[test]
fn every_node_and_mark_renders_to_its_element() {
    let none = Refs::new();
    let text =
        |t: &str, marks: serde_json::Value| json!({ "type": "text", "text": t, "marks": marks });
    let p = |inline: serde_json::Value| json!({ "type": "paragraph", "content": inline });
    let cases = [
        (
            json!([p(json!([{ "type": "text", "text": "plain" }]))]),
            "<p>plain</p>",
        ),
        (
            json!([p(json!([text("b", json!([{ "type": "bold" }]))]))]),
            "<p><strong>b</strong></p>",
        ),
        (
            json!([p(json!([text("i", json!([{ "type": "italic" }]))]))]),
            "<p><em>i</em></p>",
        ),
        (
            json!([p(json!([text("s", json!([{ "type": "strike" }]))]))]),
            "<p><s>s</s></p>",
        ),
        (
            json!([p(json!([text("c", json!([{ "type": "code" }]))]))]),
            "<p><code>c</code></p>",
        ),
        // Marks nest in one fixed order, whatever order they were sent in.
        (
            json!([p(json!([text(
                "x",
                json!([{ "type": "code" }, { "type": "strike" }, { "type": "italic" }, { "type": "bold" }])
            )]))]),
            "<p><strong><em><s><code>x</code></s></em></strong></p>",
        ),
        (
            json!([p(
                json!([{ "type": "text", "text": "a" }, { "type": "hardBreak" }, { "type": "text", "text": "b" }])
            )]),
            "<p>a<br>b</p>",
        ),
        (
            json!([{ "type": "paragraph" }, p(json!([{ "type": "text", "text": "x" }]))]),
            "<p>x</p>",
        ),
        (
            json!([{ "type": "bulletList", "content": [{ "type": "listItem", "content": [p(json!([{ "type": "text", "text": "one" }]))] }] }]),
            "<ul><li><p>one</p></li></ul>",
        ),
        (
            json!([{ "type": "orderedList", "content": [{ "type": "listItem", "content": [p(json!([{ "type": "text", "text": "one" }]))] }] }]),
            "<ol><li><p>one</p></li></ol>",
        ),
        (
            json!([{ "type": "orderedList", "attrs": { "start": 3 }, "content": [{ "type": "listItem", "content": [] }] }]),
            "<ol start=\"3\"><li></li></ol>",
        ),
        (
            json!([{ "type": "blockquote", "content": [p(json!([{ "type": "text", "text": "q" }]))] }]),
            "<blockquote><p>q</p></blockquote>",
        ),
        (
            json!([{ "type": "codeBlock", "content": [{ "type": "text", "text": "a <b> & \"c\"\n  d" }] }]),
            "<pre><code>a &lt;b&gt; &amp; &quot;c&quot;\n  d</code></pre>",
        ),
        // A link to the web opens in a new tab without a referrer; one into the application stays.
        (
            json!([p(json!([text(
                "site",
                json!([{ "type": "link", "attrs": { "href": "https://example.com/?a=1&b=2" } }])
            )]))]),
            "<p><a href=\"https://example.com/?a=1&amp;b=2\" rel=\"noopener noreferrer nofollow\" target=\"_blank\">site</a></p>",
        ),
        (
            json!([p(json!([text(
                "page",
                json!([{ "type": "link", "attrs": { "href": "/d/1" } }, { "type": "bold" }])
            )]))]),
            "<p><a href=\"/d/1\" rel=\"noopener noreferrer nofollow\"><strong>page</strong></a></p>",
        ),
        // Text is text.
        (
            json!([p(
                json!([{ "type": "text", "text": "<script>alert('x')</script> & <img src=x onerror=1>" }])
            )]),
            "<p>&lt;script&gt;alert('x')&lt;/script&gt; &amp; &lt;img src=x onerror=1&gt;</p>",
        ),
    ];
    for (content, want) in cases {
        let html = render(content.clone(), &none);
        assert_eq!(html, want, "{content}");
        check(&html);
    }
}

#[test]
fn mentions_show_what_the_viewer_may_see() {
    let (ada, team, page, row, gone) = (
        Uuid::from_u128(1),
        Uuid::from_u128(2),
        Uuid::from_u128(3),
        Uuid::from_u128(4),
        Uuid::from_u128(5),
    );
    let refs = Refs::from([
        target(ada, "user", "ada <b>", None),
        target(team, "group", "Design", None),
        target(page, "document", "Road\"map", Some("/d/3")),
        target(row, "row", "", Some("/t/9/r/4")),
    ]);
    let m = |id: Uuid| json!([{ "type": "paragraph", "content": [{ "type": "mention", "attrs": { "id": id } }] }]);
    assert_eq!(
        render(m(ada), &refs),
        format!("<p><span class=\"mention\" data-mention=\"{ada}\">@ada &lt;b&gt;</span></p>")
    );
    assert_eq!(
        render(m(team), &refs),
        format!("<p><span class=\"mention\" data-mention=\"{team}\">@Design</span></p>")
    );
    let chip = render(m(page), &refs);
    assert!(chip.starts_with(&format!(
        "<p><a class=\"ref-chip\" href=\"/d/3\" data-ref=\"{page}\"><svg class=\"icon icon--sm\""
    )));
    assert!(chip.ends_with("</svg><span>Road&quot;map</span></a></p>"));
    assert_eq!(check(&chip), "Road\"map");
    assert_eq!(check(&render(m(row), &refs)), "Untitled");
    // A target the viewer cannot read has no name and no address.
    let hidden = render(m(gone), &refs);
    assert!(hidden.starts_with(&format!(
        "<p><span class=\"ref-chip ref-chip--none\" data-ref=\"{gone}\">"
    )));
    assert_eq!(check(&hidden), "No access");
    assert!(!hidden.contains("href"));

    for (facet, icon) in [
        ("user", "user"),
        ("group", "users"),
        ("row", "rows-3"),
        ("message", "message-square"),
        ("document", "file-text"),
        ("space", "folder"),
        ("ticket", "ticket"),
        ("whatever", "list"),
    ] {
        assert_eq!(ref_icon(facet), icon);
    }
    assert_eq!(
        mention(ada, &refs).into_string(),
        format!("<span class=\"mention\" data-mention=\"{ada}\">@ada &lt;b&gt;</span>")
    );
}

#[test]
fn a_link_that_is_not_allowed_is_never_rendered_as_one() {
    // The validator refuses these; the renderer is given them directly, as if stored
    // content had been written by something else.
    for href in [
        "javascript:alert(1)",
        "JaVaScRiPt:alert(1)",
        "data:text/html,x",
        "vbscript:x",
        "\tjavascript:x",
        "java\nscript:x",
        "//evil.example",
        "/\\evil.example",
        "ftp://x",
        "x",
        "",
    ] {
        let inl = [Inline::Text {
            text: "click".into(),
            marks: content::Marks {
                link: Some(href.into()),
                bold: true,
                ..Default::default()
            },
        }];
        let html = blocks(&[Block::Paragraph(inl.to_vec())], &Refs::new()).into_string();
        assert_eq!(html, "<p><strong>click</strong></p>", "{href:?}");
    }
    // Surrounding spaces are stripped, here too.
    let inl = vec![Inline::Text {
        text: "x".into(),
        marks: content::Marks {
            link: Some("  /d/1 ".into()),
            ..Default::default()
        },
    }];
    assert_eq!(
        blocks(&[Block::Paragraph(inl)], &Refs::new()).into_string(),
        "<p><a href=\"/d/1\" rel=\"noopener noreferrer nofollow\">x</a></p>"
    );
}

#[test]
fn stored_content_that_does_not_validate_falls_back_to_the_plain_text() {
    let refs = Refs::new();
    for stored in [
        json!({ "type": "doc", "content": [{ "type": "script", "content": [] }] }),
        json!(null),
        json!("<b>x</b>"),
        json!({}),
    ] {
        let html = rich(&stored, "line <one>\n\nline & two", &refs).into_string();
        assert_eq!(html, "<p>line &lt;one&gt;</p><p></p><p>line &amp; two</p>");
        check(&html);
    }
    assert_eq!(rich(&json!(null), "", &refs).into_string(), "");
}

fn hostile() -> impl Strategy<Value = String> {
    prop_oneof![
        "\\PC{0,30}",
        "[<>&\"'/= a-z]{0,30}",
        Just("<script>alert(1)</script>".to_string()),
        Just("\"><img src=x onerror=alert(1)>".to_string()),
        Just("</p></li></ul><a href=\"javascript:x\">".to_string()),
        Just("&lt;&amp;&#39;&#x3c;".to_string()),
    ]
}

proptest! {
    /// For arbitrary text in every place text can be, the HTML parsed again holds only
    /// elements and attributes of the renderer's fixed set, and exactly the text put in.
    #[test]
    fn rendered_html_holds_only_the_fixed_set_and_the_text_round_trips(
        a in hostile(), b in hostile(), c in hostile(), title in hostile(), href in hostile(),
        bold in any::<bool>(), code in any::<bool>(), known in any::<bool>(),
    ) {
        // Empty pieces of text are dropped by the validator.
        let (a, b) = (format!("a{a}"), format!("b{b}"));
        let (person, page) = (Uuid::from_u128(1), Uuid::from_u128(2));
        let mut refs = Refs::from([target(person, "user", &title, None)]);
        if known {
            refs.insert(page, Ref { id: page, facet: "document".into(), title: title.clone(), url: Some("/d/2".into()) });
        }
        let mut marks = Vec::new();
        if bold { marks.push(json!({ "type": "bold" })); }
        if code { marks.push(json!({ "type": "code" })); }
        // The link is given a hostile address; when the rule refuses it the message is not
        // valid, so the address the test uses is the rule's own answer or a safe one.
        let link = content::link_target(&href).unwrap_or_else(|| "/safe".to_string());
        marks.push(json!({ "type": "link", "attrs": { "href": link } }));
        let stored = doc(json!([
            { "type": "paragraph", "content": [
                { "type": "text", "text": a, "marks": marks },
                { "type": "mention", "attrs": { "id": person } },
                { "type": "mention", "attrs": { "id": page } },
            ]},
            { "type": "bulletList", "content": [{ "type": "listItem", "content": [
                { "type": "blockquote", "content": [{ "type": "paragraph", "content": [{ "type": "text", "text": b }] }] }
            ]}]},
            { "type": "codeBlock", "content": [{ "type": "text", "text": c }] },
        ]));
        let html = rich(&stored, "", &refs).into_string();
        let text = check(&html);
        let shown = if title.trim().is_empty() { "Untitled".to_string() } else { title.clone() };
        let chip = if known { shown } else { "No access".to_string() };
        prop_assert_eq!(text, format!("{a}@{title}{chip}{b}{c}"));
    }
}
