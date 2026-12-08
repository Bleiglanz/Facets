//! Messages as HTML: the rendered content, one message, a page of messages, and the
//! section (comments, a channel, a thread) with its composer.
//!
//! Message content is rendered here, on the server, from the validated JSON. The browser
//! never builds message HTML from content.

use super::{avatar, icon, icon_class, iso};
use crate::model::content::{self, Block, Inline};
use crate::model::messages::{Message, Rights};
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
                    @match &marks.link {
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

fn blocks(list: &[Block], refs: &Refs) -> Markup {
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

/// Who looks at a list of messages, and what they may do there.
#[derive(Debug, Clone, Copy)]
pub struct Viewer {
    pub id: Uuid,
    pub rights: Rights,
    /// Top-level channel messages can be replied to in a thread.
    pub threads: bool,
}

/// "10:42" in UTC; `web/messages.ts` rewrites it in the reader's time zone.
fn clock(t: time::OffsetDateTime) -> String {
    format!("{:02}:{:02}", t.hour(), t.minute())
}

pub fn message(m: &Message, refs: &Refs, viewer: Viewer) -> Markup {
    let name = m.author_name.as_deref().unwrap_or("Someone");
    let own = m.author == viewer.id;
    html! {
        article class="msg" id={"m-" (m.id)} data-id=(m.id) data-author=(m.author)
            data-ts=(iso(m.created_at)) data-container=(m.container_id) {
            div class="msg__gutter" {
                (avatar(m.author, name, "lg"))
                time class="msg__time-short" datetime=(iso(m.created_at)) data-clock { (clock(m.created_at)) }
            }
            div class="msg__main" {
                header class="msg__head" {
                    span class="msg__author" { (name) }
                    time class="msg__time" datetime=(iso(m.created_at)) data-clock { (clock(m.created_at)) }
                }
                div class="msg__body rich" {
                    (rich(&m.content, &m.body, refs))
                    @if m.edited_at.is_some() {
                        span class="msg__edited" title=[m.edited_at.map(super::absolute_date)] { "(edited)" }
                    }
                }
                (super::files::message_files(&m.files))
                @if !m.made.is_empty() {
                    div class="msg__made" data-made {
                        span class="faint" { "Made from this:" }
                        @for r in &m.made {
                            a class="ref-chip" href=[r.url.as_deref()] {
                                (icon_class(ref_icon(&r.facet), "icon icon--sm"))
                                span class="truncate" { (super::layout::display_title(&r.title)) }
                            }
                        }
                    }
                }
                @if viewer.threads && m.replies > 0 {
                    button type="button" class="msg__thread" data-msg-action="thread" {
                        (icon_class("message-square", "icon icon--sm"))
                        span data-reply-count=(m.replies) { (super::count_label(m.replies as usize, "reply").replace("replys", "replies")) }
                        @if let Some(t) = m.last_reply {
                            span class="msg__thread-last" { "Last reply " (super::time_ago(t)) }
                        }
                    }
                }
            }
            div class="msg__tools" role="toolbar" aria-label="Message actions" {
                @if viewer.threads {
                    button type="button" class="icon-btn icon-btn--xs" data-msg-action="thread"
                        aria-label="Reply in thread" data-tooltip="Reply in thread" { (icon("message-square")) }
                }
                @if own {
                    button type="button" class="icon-btn icon-btn--xs" data-msg-action="edit"
                        aria-label="Edit message" data-tooltip="Edit" { (icon("pencil")) }
                }
                button type="button" class="icon-btn icon-btn--xs" data-msg-action="ticket"
                    aria-label="Make a ticket from this" data-tooltip="Make a ticket" { (icon("ticket")) }
                button type="button" class="icon-btn icon-btn--xs" data-msg-action="document"
                    aria-label="Make a document from this" data-tooltip="Make a document" { (icon("file-plus")) }
                button type="button" class="icon-btn icon-btn--xs" data-msg-action="link"
                    aria-label="Copy link" data-tooltip="Copy link" { (icon("link")) }
                @if own || viewer.rights.can_moderate() {
                    button type="button" class="icon-btn icon-btn--xs" data-msg-action="delete"
                        aria-label="Delete message" data-tooltip="Delete" { (icon("trash-2")) }
                }
            }
        }
    }
}

/// A page of messages, oldest first, with the control that loads the page before it.
pub fn items(
    container: Uuid,
    messages: &[Message],
    more: bool,
    refs: &Refs,
    viewer: Viewer,
) -> Markup {
    html! {
        @if more && let Some(first) = messages.first() {
            button type="button" class="msg-more" data-msg-more data-before=(first.id)
                data-container=(container) { "Show earlier messages" }
        }
        @for m in messages { (message(m, refs, viewer)) }
    }
}

/// What a section of messages is for; it decides the wording.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Comments,
    Channel,
    Thread,
}

impl Kind {
    fn name(self) -> &'static str {
        match self {
            Kind::Comments => "comments",
            Kind::Channel => "channel",
            Kind::Thread => "thread",
        }
    }
    fn placeholder(self) -> &'static str {
        match self {
            Kind::Comments => "Add a comment",
            Kind::Channel => "Write a message",
            Kind::Thread => "Reply in thread",
        }
    }
}

/// The list and the composer for one container of messages. The list has an empty state;
/// loading and failure states are shown by `web/messages.ts` when it fetches.
pub fn list_and_composer(
    kind: Kind,
    container: Uuid,
    messages: &[Message],
    more: bool,
    refs: &Refs,
    viewer: Viewer,
) -> Markup {
    html! {
        div class={"msgs msgs--" (kind.name())} data-messages=(container) data-kind=(kind.name())
            data-viewer=(viewer.id) {
            div class="msgs__scroll" data-msg-scroll {
                div class="msg-list" data-msg-list role="log" aria-label=(match kind {
                    Kind::Comments => "Comments", Kind::Channel => "Messages", Kind::Thread => "Replies" }) {
                    (items(container, messages, more, refs, viewer))
                }
                @if messages.is_empty() {
                    p class="msgs__empty" data-msg-empty {
                        @match kind {
                            Kind::Comments => "No comments yet.",
                            Kind::Channel => "No messages yet. Say hello.",
                            Kind::Thread => "No replies yet.",
                        }
                    }
                }
            }
            @if kind != Kind::Comments {
                button type="button" class="msgs__pill" data-msg-pill hidden {
                    (icon_class("arrow-down", "icon icon--sm")) "New messages"
                }
            }
            @if viewer.rights.can_post() {
                (composer(container, kind.placeholder()))
            } @else {
                p class="msgs__note" {
                    (icon_class("lock", "icon icon--sm"))
                    @match kind {
                        Kind::Comments => "You can read the comments here, but not add any.",
                        _ => "You can read here, but not write.",
                    }
                }
            }
        }
    }
}

/// Where the composer mounts: a small editor without collaboration.
pub fn composer(container: Uuid, placeholder: &str) -> Markup {
    html! {
        div class="composer" data-composer data-container=(container) data-placeholder=(placeholder) {
            div class="composer__editor" data-composer-editor {}
            div class="composer__files" data-composer-files hidden {}
            div class="composer__bar" {
                button type="button" class="icon-btn icon-btn--sm" data-composer-attach
                    aria-label="Attach files" title="Attach files" { (icon("paperclip")) }
                span class="composer__hint" { kbd { "Enter" } " to send, " kbd { "Shift" } " + " kbd { "Enter" } " for a new line" }
                button type="button" class="btn btn--primary btn--sm" data-composer-send disabled {
                    (icon("send")) span class="btn__label" { "Send" }
                }
            }
        }
    }
}

/// The comments section below a document, a ticket, a row or a file.
pub fn comments(
    container: Uuid,
    messages: &[Message],
    more: bool,
    refs: &Refs,
    viewer: Viewer,
) -> Markup {
    html! {
        section class="comments" id="comments" aria-labelledby="comments-title" {
            h2 class="section__title" id="comments-title" {
                (icon("message-square")) "Comments"
            }
            (list_and_composer(Kind::Comments, container, messages, more, refs, viewer))
        }
    }
}
