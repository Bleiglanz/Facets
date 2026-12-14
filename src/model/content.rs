//! Message content: editor JSON with a closed set of node types.
//!
//! The browser sends the composer's document; nothing of it is trusted. [`parse`] accepts
//! exactly paragraph, text (bold, italic, strike, code, link), bullet and ordered lists,
//! blockquote, code block, hard break and mention, and rejects everything else: other
//! nodes and marks, and attributes the editor does not write for them. What is
//! stored is rebuilt from the parsed tree, the plain-text `body` and the mention ids are
//! derived here, and the HTML is rendered on the server (`views::message_html`).

use crate::db::{AppError, AppResult};
use serde_json::{Value, json};
use std::collections::HashMap;
use uuid::Uuid;

/// The most text a message may hold, in characters.
pub const MAX_TEXT: usize = 20_000;
/// How deep lists and quotes may nest.
pub const MAX_DEPTH: usize = 8;
/// The most nodes (blocks, list items, pieces of text, breaks, mentions) of a message.
pub const MAX_NODES: usize = 2_000;
/// The longest link address, in bytes.
pub const MAX_HREF: usize = 2_000;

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

/// The attributes a node or a mark may carry are those the editor writes for it; any
/// other is refused. What is stored is rebuilt from the parsed tree, so even the allowed
/// ones survive only where this module keeps them.
fn attrs(v: &Value, allowed: &[&str]) -> AppResult<()> {
    match v.get("attrs") {
        None | Some(Value::Null) => Ok(()),
        Some(Value::Object(m)) => match m.keys().find(|k| !allowed.contains(&k.as_str())) {
            None => Ok(()),
            Some(k) => Err(bad(&format!("the attribute \"{k}\" is not supported"))),
        },
        Some(_) => Err(bad("its structure is not valid")),
    }
}

/// The one rule for where a link may lead (implementation3.md section 3): an `http`,
/// `https` or `mailto` address, or a path inside the application. Returns the address to
/// use, or None when the link is not allowed.
///
/// Spaces around the address are dropped. A control character anywhere refuses it:
/// browsers skip tabs and line breaks inside an address, which is how "java\tscript:" gets
/// past a naive check. A path starts with one slash; "//host" and "/\host" leave the
/// application and are refused, as is every other scheme and every relative path.
pub fn link_target(href: &str) -> Option<String> {
    let h = href.trim_matches(' ');
    if h.is_empty() || h.len() > MAX_HREF || h.chars().any(|c| c.is_control() || c == '\\') {
        return None;
    }
    if h.chars().any(char::is_whitespace) {
        return None;
    }
    if let Some(rest) = h.strip_prefix('/') {
        return (!rest.starts_with('/')).then(|| h.to_string());
    }
    let lower = h.to_ascii_lowercase();
    for scheme in ["https://", "http://"] {
        if let Some(rest) = lower.strip_prefix(scheme) {
            // A host is needed: "https://" and "https:///x" lead nowhere.
            let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
            return (!host.is_empty()).then(|| h.to_string());
        }
    }
    if let Some(rest) = lower.strip_prefix("mailto:") {
        return (!rest.is_empty()).then(|| h.to_string());
    }
    None
}

fn clean_href(href: &str) -> AppResult<String> {
    link_target(href).ok_or_else(|| bad("it contains a link that is not allowed"))
}

/// Counts the nodes of a message while it is parsed.
struct Budget(usize);

impl Budget {
    fn take(&mut self) -> AppResult<()> {
        self.0 += 1;
        if self.0 > MAX_NODES {
            return Err(bad("it has too many parts"));
        }
        Ok(())
    }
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
            "bold" => {
                attrs(mark, &[])?;
                m.bold = true
            }
            "italic" => {
                attrs(mark, &[])?;
                m.italic = true
            }
            "strike" => {
                attrs(mark, &[])?;
                m.strike = true
            }
            "code" => {
                attrs(mark, &[])?;
                m.code = true
            }
            "link" => {
                attrs(mark, &["href", "target", "rel", "class", "title"])?;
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

fn parse_inline(nodes: &[Value], budget: &mut Budget) -> AppResult<Vec<Inline>> {
    let mut out = Vec::new();
    for n in nodes {
        budget.take()?;
        match kind(n)? {
            "text" => {
                attrs(n, &[])?;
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
            "hardBreak" => {
                attrs(n, &[])?;
                out.push(Inline::HardBreak)
            }
            "mention" => {
                attrs(n, &["id", "label", "facet", "mentionSuggestionChar"])?;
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

fn parse_items(nodes: &[Value], depth: usize, budget: &mut Budget) -> AppResult<Vec<Vec<Block>>> {
    let mut items = Vec::new();
    for n in nodes {
        budget.take()?;
        if kind(n)? != "listItem" {
            return Err(bad("a list holds something that is not a list item"));
        }
        attrs(n, &[])?;
        items.push(parse_blocks(children(n)?, depth + 1, budget)?);
    }
    Ok(items)
}

fn parse_blocks(nodes: &[Value], depth: usize, budget: &mut Budget) -> AppResult<Vec<Block>> {
    if depth > MAX_DEPTH {
        return Err(bad("it is nested too deeply"));
    }
    let mut out = Vec::new();
    for n in nodes {
        budget.take()?;
        out.push(match kind(n)? {
            "paragraph" => {
                attrs(n, &[])?;
                Block::Paragraph(parse_inline(children(n)?, budget)?)
            }
            "bulletList" => {
                attrs(n, &[])?;
                Block::BulletList(parse_items(children(n)?, depth, budget)?)
            }
            "orderedList" => {
                attrs(n, &["start", "type"])?;
                Block::OrderedList {
                    start: n
                        .pointer("/attrs/start")
                        .and_then(Value::as_i64)
                        .unwrap_or(1)
                        .clamp(0, 1_000_000),
                    items: parse_items(children(n)?, depth, budget)?,
                }
            }
            "blockquote" => {
                attrs(n, &[])?;
                Block::Blockquote(parse_blocks(children(n)?, depth + 1, budget)?)
            }
            "codeBlock" => {
                attrs(n, &["language"])?;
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
    let mut blocks = parse_blocks(children(v)?, 0, &mut Budget(0))?;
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
                            // A linked object by what it is, never by its title: the
                            // body is shown where the message is not (search, excerpts,
                            // the inbox), also to people who may not read the object.
                            Some(l) => {
                                s.push('[');
                                s.push_str(match l.facet.as_str() {
                                    "datatable" => "table",
                                    other => other,
                                });
                                s.push(']');
                            }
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
    /// people as "@name" and linked objects as what they are ("[document]"), without
    /// their titles (`message_body` in sql/07_security.sql is the same projection).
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
#[path = "content_tests.rs"]
mod tests;
