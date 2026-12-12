//! Message content as HTML.
//!
//! This is the whole renderer: the elements it writes are p, ul, ol, li, blockquote, pre,
//! code, strong, em, s, br, a and span, plus the icon of a link chip. Text is escaped by
//! the template; a link's target passes the link rule of `model::content` once more.

use super::icon_class;
use crate::model::content::{self, Block, Inline};
use crate::model::refs::Ref;
use maud::{Markup, html};
use serde_json::Value;
use std::collections::HashMap;
use uuid::Uuid;

pub type Refs = HashMap<Uuid, Ref>;

/// The icon of what a reference points to.
pub fn ref_icon(facet: &str) -> &'static str {
    match facet {
        "user" => "user",
        "group" => "users",
        "row" => "rows-3",
        "message" => "message-square",
        other => super::facet_icon_name(other),
    }
}

/// A mention: a person by name, any other object as a link chip with its current title,
/// or "No access" when the viewer cannot read the target.
pub fn mention(id: Uuid, refs: &Refs) -> Markup {
    match refs.get(&id) {
        Some(r) if r.is_person() => html! {
            span class="mention" data-mention=(id) { "@" (r.title) }
        },
        Some(r) => html! {
            a class="ref-chip" href=[r.url.as_deref()] data-ref=(id) {
                (icon_class(ref_icon(&r.facet), "icon icon--sm"))
                span { (super::layout::display_title(&r.title)) }
            }
        },
        None => html! {
            span class="ref-chip ref-chip--none" data-ref=(id) {
                (icon_class("lock", "icon icon--sm")) span { "No access" }
            }
        },
    }
}

fn inline(inl: &[Inline], refs: &Refs) -> Markup {
    html! {
        @for i in inl {
            @match i {
                Inline::Text { text, marks } => {
                    @let t = html! { (text) };
                    @let t = if marks.code { html! { code { (t) } } } else { t };
                    @let t = if marks.strike { html! { s { (t) } } } else { t };
                    @let t = if marks.italic { html! { em { (t) } } } else { t };
                    @let t = if marks.bold { html! { strong { (t) } } } else { t };
                    // The link rule is applied again here: a target that is not allowed
                    // is not rendered as a link, whatever let it get this far.
                    @match marks.link.as_deref().and_then(content::link_target) {
                        Some(href) => a href=(href) rel="noopener noreferrer nofollow"
                            target=[(!href.starts_with('/')).then_some("_blank")] { (t) },
                        None => (t),
                    }
                },
                Inline::HardBreak => br;,
                Inline::Mention(id) => (mention(*id, refs)),
            }
        }
    }
}

pub fn blocks(list: &[Block], refs: &Refs) -> Markup {
    html! {
        @for b in list {
            @match b {
                Block::Paragraph(inl) => p { (inline(inl, refs)) },
                Block::BulletList(items) => ul {
                    @for it in items { li { (blocks(it, refs)) } }
                },
                Block::OrderedList { start, items } => ol start=[(*start != 1).then_some(*start)] {
                    @for it in items { li { (blocks(it, refs)) } }
                },
                Block::Blockquote(inner) => blockquote { (blocks(inner, refs)) },
                Block::CodeBlock(text) => pre { code { (text) } },
            }
        }
    }
}

/// The content of a message as HTML. Stored content that does not validate (it cannot have
/// been written by this server) falls back to the plain text.
pub fn rich(stored: &Value, body: &str, refs: &Refs) -> Markup {
    match content::parse(stored) {
        Ok(c) => blocks(&c.blocks, refs),
        Err(_) => html! { @for line in body.lines() { p { (line) } } },
    }
}

/// How many message bodies are kept rendered.
const SHARED_BODIES: usize = 5000;

static BODIES: std::sync::LazyLock<crate::render_cache::RenderCache> =
    std::sync::LazyLock::new(|| crate::render_cache::RenderCache::new(SHARED_BODIES));

/// The content of a message as HTML that is the same for every reader, rendered once per
/// message and edit (`stamp` is the time of its last edit). None when the content mentions
/// someone or something: what a mention shows depends on who reads it, and when.
pub fn shared(id: Uuid, stamp: i128, stored: &Value, body: &str) -> Option<std::sync::Arc<str>> {
    BODIES.get(id, stamp, || match content::parse(stored) {
        Ok(c) if !c.mentions().is_empty() => None,
        _ => Some(rich(stored, body, &Refs::new()).into_string()),
    })
}

#[cfg(test)]
#[path = "message_html_tests.rs"]
mod tests;
