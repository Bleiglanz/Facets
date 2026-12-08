//! Message content: editor JSON with a closed set of node types.
//!
//! The browser sends the composer's document; nothing of it is trusted. [`parse`] accepts
//! exactly paragraph, text (bold, italic, strike, code, link), bullet and ordered lists,
//! blockquote, code block, hard break and mention, and rejects everything else. What is
//! stored is rebuilt from the parsed tree, the plain-text `body` and the mention ids are
//! derived here, and the HTML is rendered on the server (`views::messages`).

use crate::db::{AppError, AppResult};
use serde_json::{Value, json};
use std::collections::HashMap;
use uuid::Uuid;

/// The most text a message may hold, in characters.
pub const MAX_TEXT: usize = 20_000;
/// How deep lists and quotes may nest.
const MAX_DEPTH: usize = 8;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Marks {
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub code: bool,
    pub link: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Inline {
    Text {
        text: String,
        marks: Marks,
    },
    HardBreak,
    /// A person, a group or a linked object. Only the id is kept; the name shown is looked
    /// up when the message is rendered, under the viewer's rights.
    Mention(Uuid),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Block {
    Paragraph(Vec<Inline>),
    BulletList(Vec<Vec<Block>>),
    OrderedList { start: i64, items: Vec<Vec<Block>> },
    Blockquote(Vec<Block>),
    CodeBlock(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Content {
    pub blocks: Vec<Block>,
}

fn bad(what: &str) -> AppError {
    AppError::Rule(format!("This message cannot be sent: {what}"))
}

fn kind(v: &Value) -> AppResult<&str> {
    v.get("type")
        .and_then(Value::as_str)
        .ok_or_else(|| bad("a part of it has no type"))
}

fn children(v: &Value) -> AppResult<&[Value]> {
    match v.get("content") {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(a)) => Ok(a),
        Some(_) => Err(bad("its structure is not valid")),
    }
}

/// Links may point to the web, to a mail address or into the application.
fn clean_href(href: &str) -> AppResult<String> {
    let h = href.trim();
    let lower = h.to_ascii_lowercase();
    let ok = lower.starts_with("https://")
        || lower.starts_with("http://")
        || lower.starts_with("mailto:")
        || (h.starts_with('/') && !h.starts_with("//"));
    if !ok || h.len() > 2000 || h.chars().any(|c| c.is_control()) {
        return Err(bad("it contains a link that is not allowed"));
    }
    Ok(h.to_string())
}

fn parse_marks(v: &Value) -> AppResult<Marks> {
    let mut m = Marks::default();
    let list = match v.get("marks") {
        None | Some(Value::Null) => return Ok(m),
        Some(Value::Array(a)) => a,
        Some(_) => return Err(bad("its formatting is not valid")),
    };
    for mark in list {
        match kind(mark)? {
            "bold" => m.bold = true,
            "italic" => m.italic = true,
            "strike" => m.strike = true,
            "code" => m.code = true,
            "link" => {
                let href = mark
                    .pointer("/attrs/href")
                    .and_then(Value::as_str)
                    .ok_or_else(|| bad("it contains a link without an address"))?;
                m.link = Some(clean_href(href)?);
            }
            other => return Err(bad(&format!("the formatting \"{other}\" is not supported"))),
        }
    }
    Ok(m)
}

fn parse_inline(nodes: &[Value]) -> AppResult<Vec<Inline>> {
    let mut out = Vec::with_capacity(nodes.len());
    for n in nodes {
        match kind(n)? {
            "text" => {
                let text = n
                    .get("text")
                    .and_then(Value::as_str)
                    .ok_or_else(|| bad("a piece of text is missing"))?;
                if text.is_empty() {
                    continue;
                }
                out.push(Inline::Text {
                    text: text.to_string(),
                    marks: parse_marks(n)?,
                });
            }
            "hardBreak" => out.push(Inline::HardBreak),
            "mention" => {
                let id = n
                    .pointer("/attrs/id")
                    .and_then(Value::as_str)
                    .and_then(|s| s.parse::<Uuid>().ok())
                    .ok_or_else(|| bad("a mention has no valid target"))?;
                out.push(Inline::Mention(id));
            }
            other => return Err(bad(&format!("\"{other}\" is not supported in a message"))),
        }
    }
    Ok(out)
}

fn parse_items(nodes: &[Value], depth: usize) -> AppResult<Vec<Vec<Block>>> {
    let mut items = Vec::with_capacity(nodes.len());
    for n in nodes {
        if kind(n)? != "listItem" {
            return Err(bad("a list holds something that is not a list item"));
        }
        items.push(parse_blocks(children(n)?, depth + 1)?);
    }
    Ok(items)
}

fn parse_blocks(nodes: &[Value], depth: usize) -> AppResult<Vec<Block>> {
    if depth > MAX_DEPTH {
        return Err(bad("it is nested too deeply"));
    }
    let mut out = Vec::with_capacity(nodes.len());
    for n in nodes {
        out.push(match kind(n)? {
            "paragraph" => Block::Paragraph(parse_inline(children(n)?)?),
            "bulletList" => Block::BulletList(parse_items(children(n)?, depth)?),
            "orderedList" => Block::OrderedList {
                start: n
                    .pointer("/attrs/start")
                    .and_then(Value::as_i64)
                    .unwrap_or(1)
                    .clamp(0, 1_000_000),
                items: parse_items(children(n)?, depth)?,
            },
            "blockquote" => Block::Blockquote(parse_blocks(children(n)?, depth + 1)?),
            "codeBlock" => {
                let mut text = String::new();
                for c in children(n)? {
                    if kind(c)? != "text" {
                        return Err(bad("a code block holds something that is not text"));
                    }
                    text.push_str(c.get("text").and_then(Value::as_str).unwrap_or_default());
                }
                Block::CodeBlock(text)
            }
            other => return Err(bad(&format!("\"{other}\" is not supported in a message"))),
        });
    }
    Ok(out)
}

/// Validates the composer's JSON. Anything outside the closed set is an error (422).
pub fn parse(v: &Value) -> AppResult<Content> {
    if kind(v)? != "doc" {
        return Err(bad("it is not a document"));
    }
    let mut blocks = parse_blocks(children(v)?, 0)?;
    // The editor keeps an empty paragraph after a list or a code block; it is not content.
    let empty = |b: &Block| matches!(b, Block::Paragraph(inl) if inl.is_empty());
    while blocks.last().is_some_and(empty) {
        blocks.pop();
    }
    let lead = blocks.iter().take_while(|b| empty(b)).count();
    blocks.drain(..lead);
    let content = Content { blocks };
    if content.text_len() > MAX_TEXT {
        return Err(AppError::Rule(format!(
            "This message is too long ({MAX_TEXT} characters at most)"
        )));
    }
    Ok(content)
}

/// What a mention shows: the current name or title of its target, and what the target is.
#[derive(Debug, Clone)]
pub struct Label {
    pub text: String,
    pub facet: String,
}

impl Label {
    pub fn person(&self) -> bool {
        matches!(self.facet.as_str(), "user" | "group")
    }
}

pub type Labels = HashMap<Uuid, Label>;

fn inline_json(inl: &[Inline], labels: &Labels) -> Vec<Value> {
    inl.iter()
        .map(|i| match i {
            Inline::Text { text, marks } => {
                let mut m = Vec::new();
                if marks.bold {
                    m.push(json!({ "type": "bold" }));
                }
                if marks.italic {
                    m.push(json!({ "type": "italic" }));
                }
                if marks.strike {
                    m.push(json!({ "type": "strike" }));
                }
                if marks.code {
                    m.push(json!({ "type": "code" }));
                }
                if let Some(href) = &marks.link {
                    m.push(json!({ "type": "link", "attrs": { "href": href } }));
                }
                if m.is_empty() {
                    json!({ "type": "text", "text": text })
                } else {
                    json!({ "type": "text", "text": text, "marks": m })
                }
            }
            Inline::HardBreak => json!({ "type": "hardBreak" }),
            Inline::Mention(id) => match labels.get(id) {
                Some(l) => {
                    json!({ "type": "mention", "attrs": { "id": id, "label": l.text, "facet": l.facet } })
                }
                None => json!({ "type": "mention", "attrs": { "id": id } }),
            },
        })
        .collect()
}

fn blocks_json(blocks: &[Block], labels: &Labels) -> Vec<Value> {
    let items = |items: &[Vec<Block>]| -> Vec<Value> {
        items
            .iter()
            .map(|b| json!({ "type": "listItem", "content": blocks_json(b, labels) }))
            .collect()
    };
    blocks
        .iter()
        .map(|b| match b {
            Block::Paragraph(inl) if inl.is_empty() => json!({ "type": "paragraph" }),
            Block::Paragraph(inl) => {
                json!({ "type": "paragraph", "content": inline_json(inl, labels) })
            }
            Block::BulletList(it) => json!({ "type": "bulletList", "content": items(it) }),
            Block::OrderedList { start, items: it } => json!({
                "type": "orderedList", "attrs": { "start": start }, "content": items(it)
            }),
            Block::Blockquote(inner) => {
                json!({ "type": "blockquote", "content": blocks_json(inner, labels) })
            }
            Block::CodeBlock(text) if text.is_empty() => json!({ "type": "codeBlock" }),
            Block::CodeBlock(text) => json!({
                "type": "codeBlock", "content": [{ "type": "text", "text": text }]
            }),
        })
        .collect()
}

fn walk_inline<'a>(blocks: &'a [Block], f: &mut dyn FnMut(&'a Inline)) {
    for b in blocks {
        match b {
            Block::Paragraph(inl) => inl.iter().for_each(&mut *f),
            Block::BulletList(items) | Block::OrderedList { items, .. } => {
                for it in items {
                    walk_inline(it, f);
                }
            }
            Block::Blockquote(inner) => walk_inline(inner, f),
            Block::CodeBlock(_) => {}
        }
    }
}

fn lines(blocks: &[Block], names: &Labels, prefix: &str, out: &mut Vec<String>) {
    for b in blocks {
        match b {
            Block::Paragraph(inl) => {
                let mut s = String::from(prefix);
                for i in inl {
                    match i {
                        Inline::Text { text, .. } => s.push_str(text),
                        Inline::HardBreak => s.push(' '),
                        Inline::Mention(id) => match names.get(id) {
                            Some(l) if l.person() => {
                                s.push('@');
                                s.push_str(&l.text);
                            }
                            Some(l) => s.push_str(&l.text),
                            None => s.push_str("@someone"),
                        },
                    }
                }
                out.push(s);
            }
            Block::BulletList(items) | Block::OrderedList { items, .. } => {
                for it in items {
                    // The item's first block carries the bullet, as in the document projection.
                    let mut inner = Vec::new();
                    lines(it, names, "", &mut inner);
                    for (i, l) in inner.into_iter().enumerate() {
                        out.push(if i == 0 { format!("{prefix}- {l}") } else { l });
                    }
                }
            }
            Block::Blockquote(inner) => lines(inner, names, prefix, out),
            Block::CodeBlock(text) => out.extend(text.split('\n').map(str::to_string)),
        }
    }
}

impl Content {
    /// The JSON that is stored: rebuilt from the parsed tree, so nothing unknown survives.
    pub fn to_json(&self) -> Value {
        json!({ "type": "doc", "content": blocks_json(&self.blocks, &HashMap::new()) })
    }

    /// The JSON for the composer when a message is edited: mentions carry their names.
    pub fn to_editor_json(&self, labels: &Labels) -> Value {
        json!({ "type": "doc", "content": blocks_json(&self.blocks, labels) })
    }

    /// The ids mentioned, each once, in order of appearance.
    pub fn mentions(&self) -> Vec<Uuid> {
        let mut out = Vec::new();
        walk_inline(&self.blocks, &mut |i| {
            if let Inline::Mention(id) = i
                && !out.contains(id)
            {
                out.push(*id);
            }
        });
        out
    }

    /// Characters of text (code included; a mention counts as one).
    pub fn text_len(&self) -> usize {
        fn count(blocks: &[Block]) -> usize {
            blocks
                .iter()
                .map(|b| match b {
                    Block::Paragraph(inl) => inl
                        .iter()
                        .map(|i| match i {
                            Inline::Text { text, .. } => text.chars().count(),
                            _ => 1,
                        })
                        .sum(),
                    Block::BulletList(items) | Block::OrderedList { items, .. } => {
                        items.iter().map(|i| count(i)).sum()
                    }
                    Block::Blockquote(inner) => count(inner),
                    Block::CodeBlock(t) => t.chars().count(),
                })
                .sum()
        }
        count(&self.blocks)
    }

    /// Nothing but whitespace.
    pub fn is_blank(&self) -> bool {
        self.mentions().is_empty() && self.body(&HashMap::new()).trim().is_empty()
    }

    /// The plain-text projection: one line per block, list items prefixed with "- ",
    /// people as "@name" and linked objects by title, as the author could see them.
    pub fn body(&self, names: &Labels) -> String {
        let mut out = Vec::new();
        lines(&self.blocks, names, "", &mut out);
        while out.last().is_some_and(|l| l.trim().is_empty()) {
            out.pop();
        }
        out.join("\n")
    }
}

#[cfg(test)]
mod tests {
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
        assert!(
            !stored.contains("forged") && !stored.contains("onclick") && !stored.contains("rust")
        );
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
        let v =
            doc(json!([{ "type": "paragraph", "content": [{ "type": "text", "text": long }] }]));
        assert!(parse(&v).is_err());
        let blank = doc(
            json!([{ "type": "paragraph" }, { "type": "paragraph", "content": [{ "type": "text", "text": "  " }] }]),
        );
        assert!(parse(&blank).unwrap().is_blank());
    }
}
