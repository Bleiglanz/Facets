//! The editor's schema as the server knows it (security review, decision D11).
//!
//! The browser's editor drops what its schema does not know, but the document is stored
//! as a writer's client sent it. After every update of a writer the server therefore
//! takes out again what the editor could not have made: elements of unknown types,
//! attributes a node type does not have or values they cannot hold, and text formats
//! other than the editor's marks. The removal is an ordinary change of the document, made
//! by the server, so every client ends with the same content.
//!
//! Checked: node types, their attributes and the marks of text. Not checked: which node
//! may contain which (the editor's content rules); a misplaced node of a known type is
//! harmless and the editor repairs it when the page is opened.
//!
//! The lists follow `web/editor-schema.ts` and `web/docrefs.ts`; a node type or attribute
//! added there must be added here, or it is removed from every document that uses it.

use crate::model::content::link_target;
use std::collections::HashMap;
use std::sync::Arc;
use uuid::Uuid;
use yrs::types::Attrs;
use yrs::types::text::YChange;
use yrs::types::xml::{Xml, XmlFragment, XmlOut};
use yrs::{
    Any, Doc, Out, ReadTxn, Text, Transact, TransactionMut, XmlElementRef, XmlFragmentRef,
    XmlTextRef,
};

/// The longest text an attribute may hold (an image's alternative text, a link's title).
const MAX_ATTR_TEXT: usize = 1000;
/// The values the editor gives a link besides its address (the defaults of its link mark).
const LINK_TARGET: &str = "_blank";
const LINK_REL: &str = "noopener noreferrer nofollow";

fn text_of(v: &Out) -> Option<&str> {
    match v {
        Out::Any(Any::String(s)) => Some(s),
        _ => None,
    }
}

fn is_null(v: &Out) -> bool {
    matches!(v, Out::Any(Any::Null | Any::Undefined))
}

fn number_of(v: &Out) -> Option<f64> {
    match v {
        Out::Any(Any::Number(n)) => n.as_f64(),
        _ => None,
    }
}

fn is_id(v: &Out) -> bool {
    text_of(v).is_some_and(|s| s.parse::<Uuid>().is_ok())
}

/// The address of an uploaded file, the only source an image may have: `/f/<id>`.
fn is_file_src(s: &str) -> bool {
    s.strip_prefix("/f/").is_some_and(|id| {
        id.len() == 36 && id == id.to_ascii_lowercase() && id.parse::<Uuid>().is_ok()
    })
}

fn short_text(v: &Out) -> bool {
    is_null(v) || text_of(v).is_some_and(|s| s.len() <= MAX_ATTR_TEXT)
}

/// Whether a node of type `tag` exists in the editor's schema.
pub fn known_node(tag: &str) -> bool {
    matches!(
        tag,
        "paragraph"
            | "heading"
            | "blockquote"
            | "bulletList"
            | "orderedList"
            | "listItem"
            | "taskList"
            | "taskItem"
            | "codeBlock"
            | "horizontalRule"
            | "hardBreak"
            | "image"
            | "mention"
            | "embeddedView"
    )
}

/// Whether a node of type `tag` may carry the attribute `key` with `value`.
pub fn attribute_ok(tag: &str, key: &str, value: &Out) -> bool {
    match (tag, key) {
        ("heading", "level") => number_of(value).is_some_and(|n| n == 1.0 || n == 2.0 || n == 3.0),
        ("orderedList", "start") => {
            number_of(value).is_some_and(|n| n.fract() == 0.0 && (0.0..=1e9).contains(&n))
        }
        ("orderedList", "type") => {
            is_null(value)
                || text_of(value).is_some_and(|s| matches!(s, "1" | "a" | "A" | "i" | "I"))
        }
        ("taskItem", "checked") => matches!(value, Out::Any(Any::Bool(_))),
        ("codeBlock", "language") => {
            is_null(value)
                || text_of(value).is_some_and(|s| {
                    s.len() <= 40
                        && s.chars()
                            .all(|c| c.is_ascii_alphanumeric() || "+#._-".contains(c))
                })
        }
        ("image", "src") => is_null(value) || text_of(value).is_some_and(is_file_src),
        ("image", "alt" | "title") => short_text(value),
        ("image", "width" | "height") => {
            is_null(value) || number_of(value).is_some_and(|n| (0.0..=100_000.0).contains(&n))
        }
        ("mention" | "embeddedView", "id") => is_null(value) || is_id(value),
        _ => false,
    }
}

/// Whether text may carry the format `key` with `value`: the editor's marks. A link leads
/// where `link_target` allows and opens the way the editor's links do; what it looks like
/// and how it opens is not the document's to say.
pub fn mark_ok(key: &str, value: &Any) -> bool {
    match key {
        // Without attributes: whatever is stored with them is not used.
        "bold" | "italic" | "strike" | "code" => true,
        "link" => {
            let Any::Map(m) = value else { return false };
            m.iter().all(|(k, v)| match (k.as_str(), v) {
                ("href", Any::String(h)) => link_target(h).is_some_and(|t| t == h.as_ref()),
                ("target", Any::Null | Any::Undefined) => true,
                ("target", Any::String(t)) => t.as_ref() == LINK_TARGET,
                ("rel", Any::Null | Any::Undefined) => true,
                ("rel", Any::String(r)) => r.as_ref() == LINK_REL,
                ("class", Any::Null | Any::Undefined) => true,
                ("title", Any::Null | Any::Undefined) => true,
                ("title", Any::String(t)) => t.len() <= MAX_ATTR_TEXT,
                _ => false,
            }) && matches!(m.get("href"), Some(Any::String(_)))
        }
        _ => false,
    }
}

/// Something that holds child nodes: the document itself or an element.
#[derive(Clone)]
enum Parent {
    Root(XmlFragmentRef),
    Element(XmlElementRef),
}

/// What a pass over the document found to take out.
#[derive(Default)]
struct Found {
    /// Children to remove, by parent: their positions.
    children: Vec<(Parent, Vec<u32>)>,
    attributes: Vec<(XmlElementRef, String)>,
    text_attributes: Vec<(XmlTextRef, String)>,
    /// Formats to clear: text, start, length, format.
    formats: Vec<(XmlTextRef, u32, u32, String)>,
    /// Things inside a text that are no text, by text: their positions.
    embeds: Vec<(XmlTextRef, Vec<u32>)>,
}

impl Found {
    fn is_empty(&self) -> bool {
        self.children.is_empty()
            && self.attributes.is_empty()
            && self.text_attributes.is_empty()
            && self.formats.is_empty()
            && self.embeds.is_empty()
    }
}

/// Checks a text. False when the text must go as a whole: it holds an embedded string,
/// which reads like text but counts as one position, so nothing after it can be addressed.
fn check_text<T: ReadTxn>(txn: &T, text: &XmlTextRef, found: &mut Found) -> bool {
    for (key, _) in text.attributes(txn) {
        found.text_attributes.push((text.clone(), key.to_string()));
    }
    let mut at = 0u32;
    let mut embeds = Vec::new();
    for chunk in text.diff(txn, YChange::identity) {
        let len = match &chunk.insert {
            Out::Any(Any::String(s)) => s.len() as u32,
            _ => {
                embeds.push(at);
                1
            }
        };
        if let Some(attrs) = &chunk.attributes {
            for (key, value) in attrs.iter() {
                if !mark_ok(key, value) {
                    found.formats.push((text.clone(), at, len, key.to_string()));
                }
            }
        }
        at += len;
    }
    if at != text.len(txn) {
        return false;
    }
    if !embeds.is_empty() {
        found.embeds.push((text.clone(), embeds));
    }
    true
}

fn check_children<T: ReadTxn>(
    txn: &T,
    parent: Parent,
    nodes: impl Iterator<Item = XmlOut>,
    found: &mut Found,
) {
    let mut unknown = Vec::new();
    for (i, node) in nodes.enumerate() {
        match node {
            XmlOut::Element(el) => {
                let tag = el.tag().to_string();
                if !known_node(&tag) {
                    unknown.push(i as u32);
                    continue;
                }
                for (key, value) in el.attributes(txn) {
                    if !attribute_ok(&tag, key, &value) {
                        found.attributes.push((el.clone(), key.to_string()));
                    }
                }
                let children: Vec<XmlOut> = el.children(txn).collect();
                check_children(txn, Parent::Element(el), children.into_iter(), found);
            }
            XmlOut::Text(text) => {
                if !check_text(txn, &text, found) {
                    unknown.push(i as u32);
                }
            }
            XmlOut::Fragment(_) => unknown.push(i as u32),
        }
    }
    if !unknown.is_empty() {
        found.children.push((parent, unknown));
    }
}

fn find(doc: &Doc) -> Found {
    let root = super::doc::fragment(doc);
    let txn = doc.transact();
    let mut found = Found::default();
    let children: Vec<XmlOut> = root.children(&txn).collect();
    check_children(&txn, Parent::Root(root), children.into_iter(), &mut found);
    found
}

fn remove(txn: &mut TransactionMut, found: Found) {
    for (el, key) in &found.attributes {
        el.remove_attribute(txn, key);
    }
    for (text, key) in &found.text_attributes {
        text.remove_attribute(txn, key);
    }
    for (text, at, len, key) in &found.formats {
        let clear: Attrs = HashMap::from([(Arc::<str>::from(key.as_str()), Any::Null)]);
        text.format(txn, *at, *len, clear);
    }
    // From the end, so that the positions found stay right.
    for (text, mut at) in found.embeds {
        at.sort_unstable_by(|a, b| b.cmp(a));
        for i in at {
            text.remove_range(txn, i, 1);
        }
    }
    for (parent, mut at) in found.children {
        at.sort_unstable_by(|a, b| b.cmp(a));
        for i in at {
            match &parent {
                Parent::Root(f) => f.remove_range(txn, i, 1),
                Parent::Element(e) => e.remove_range(txn, i, 1),
            }
        }
    }
}

/// Takes out of `doc` what the editor's schema does not allow. True when anything was
/// removed. The document is valid afterwards: removing leaves nothing new to check.
pub fn repair(doc: &Doc) -> bool {
    let found = find(doc);
    if found.is_empty() {
        return false;
    }
    remove(&mut doc.transact_mut(), found);
    true
}

/// Whether `doc` holds only what the schema allows.
pub fn valid(doc: &Doc) -> bool {
    find(doc).is_empty()
}

#[cfg(test)]
#[path = "schema_tests.rs"]
mod tests;
