//! The rich-text document as the editor binding stores it: a Yjs XML fragment named
//! `default` holding ProseMirror nodes (elements named after node types, text in XmlText).

use yrs::types::text::TextRef;
use yrs::types::xml::{XmlElementPrelim, XmlFragment, XmlOut, XmlTextPrelim};
use yrs::updates::decoder::Decode;
use yrs::{Doc, GetString, ReadTxn, StateVector, Transact, Update, XmlFragmentRef};

pub const FRAGMENT: &str = "default";

/// Block nodes that hold inline content and become one line each.
const TEXT_BLOCKS: [&str; 3] = ["paragraph", "heading", "codeBlock"];
/// Nodes whose first text line is a list entry.
const LIST_ITEMS: [&str; 2] = ["listItem", "taskItem"];

pub fn fragment(doc: &Doc) -> XmlFragmentRef {
    doc.get_or_insert_xml_fragment(FRAGMENT)
}

/// A document from a stored state (a v1 update).
pub fn load(state: &[u8]) -> Result<Doc, yrs::error::Error> {
    let doc = Doc::new();
    fragment(&doc);
    let update = Update::decode_v1(state).map_err(yrs::error::Error::from)?;
    doc.transact_mut().apply_update(update)?;
    Ok(doc)
}

/// The full state as one v1 update.
pub fn encode(doc: &Doc) -> Vec<u8> {
    doc.transact()
        .encode_state_as_update_v1(&StateVector::default())
}

/// Fills an empty document with one paragraph per line of `text`.
pub fn fill_from_text(doc: &Doc, text: &str) {
    let frag = fragment(doc);
    let mut txn = doc.transact_mut();
    for line in text.trim_end_matches('\n').split('\n') {
        let line = line.trim_end_matches('\r');
        let p = if line.is_empty() {
            XmlElementPrelim::empty("paragraph")
        } else {
            XmlElementPrelim::new("paragraph", [XmlTextPrelim::new(line).into()])
        };
        frag.push_back(&mut txn, p);
    }
}

/// The plain-text projection: one line per block, list items prefixed with "- ".
pub fn projection(doc: &Doc) -> String {
    let frag = fragment(doc);
    let txn = doc.transact();
    let mut lines = Vec::new();
    for child in frag.children(&txn) {
        walk(&txn, &child, false, &mut lines);
    }
    while lines.last().is_some_and(|l: &String| l.is_empty()) {
        lines.pop();
    }
    lines.join("\n")
}

fn walk<T: ReadTxn>(txn: &T, node: &XmlOut, in_item: bool, lines: &mut Vec<String>) {
    let XmlOut::Element(el) = node else {
        // Bare text directly in a container: keep it.
        if let XmlOut::Text(t) = node {
            let s = AsRef::<TextRef>::as_ref(t).get_string(txn);
            if !s.is_empty() {
                lines.push(s);
            }
        }
        return;
    };
    let tag = el.tag().to_string();
    if TEXT_BLOCKS.contains(&tag.as_str()) {
        let text = inline_text(txn, el);
        let prefix = if in_item { "- " } else { "" };
        if tag == "codeBlock" {
            for (i, l) in text.split('\n').enumerate() {
                lines.push(if i == 0 {
                    format!("{prefix}{l}")
                } else {
                    l.to_string()
                });
            }
        } else {
            lines.push(format!("{prefix}{text}"));
        }
        return;
    }
    if LIST_ITEMS.contains(&tag.as_str()) {
        // The item's first block carries the bullet; further blocks are plain lines,
        // nested lists bring their own bullets.
        let mut first = true;
        for c in el.children(txn) {
            walk(txn, &c, first, lines);
            first = false;
        }
        return;
    }
    // Containers (lists, blockquote) and leaf blocks without text (horizontal rule).
    for c in el.children(txn) {
        walk(txn, &c, false, lines);
    }
}

/// The text of a text block; hard breaks become spaces.
fn inline_text<T: ReadTxn>(txn: &T, el: &yrs::XmlElementRef) -> String {
    let mut s = String::new();
    for c in el.children(txn) {
        match c {
            XmlOut::Text(t) => s.push_str(&AsRef::<TextRef>::as_ref(&t).get_string(txn)),
            XmlOut::Element(e) if e.tag().as_ref() == "hardBreak" => s.push(' '),
            XmlOut::Element(e) => s.push_str(&inline_text(txn, &e)),
            XmlOut::Fragment(_) => {}
        }
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn text_round_trips_through_paragraphs() {
        let doc = Doc::new();
        fill_from_text(&doc, "First line\n\nThird line\n");
        assert_eq!(projection(&doc), "First line\n\nThird line");
        let again = load(&encode(&doc)).unwrap();
        assert_eq!(projection(&again), "First line\n\nThird line");
        assert_eq!(fragment(&again).len(&again.transact()), 3);
    }

    #[test]
    fn empty_documents_project_to_nothing() {
        let doc = Doc::new();
        assert_eq!(projection(&doc), "");
        assert!(load(b"not an update").is_err());
    }
}
