//! The channel page, the thread panel and the "Direct messages" section of the sidebar.

use super::layout::{self, Frame, PageAttrs, display_title};
use super::messages::{self as mv, Kind, Refs, Viewer};
use super::node::{node_actions, path_ids};
use super::{avatar, count_label, empty_state, icon, icon_class, iso};
use crate::model::channels::{Channel, Direct};
use crate::model::messages::Message;
use crate::model::nodes::{Crumb, Node};
use maud::{Markup, html};
use time::OffsetDateTime;
use uuid::Uuid;

/// What the channel page shows besides its messages.
pub struct ChannelView<'a> {
    pub node: &'a Node,
    pub channel: &'a Channel,
    pub crumbs: &'a [Crumb],
    /// People who can read the channel (not shown for a direct conversation).
    pub members: i32,
    /// The other side, when this is a direct conversation.
    pub direct: Option<&'a Direct>,
    pub last_read: Option<OffsetDateTime>,
    /// A thread to open at once (`?thread=`).
    pub thread: Option<Uuid>,
}

pub fn channel_page(
    frame: Frame<'_>,
    c: ChannelView<'_>,
    messages: &[Message],
    more: bool,
    refs: &Refs,
    viewer: Viewer,
) -> Markup {
    let node = c.node;
    let can_write = node.can_write() && c.direct.is_none();
    let title = match c.direct {
        Some(d) => d.other_name.clone(),
        None => display_title(&c.channel.name).to_string(),
    };
    let header = html! {
        header class="channel__header" {
            @match c.direct {
                Some(d) => {
                    (avatar(d.other_id, &d.other_name, "lg"))
                    div class="channel__heading" {
                        h1 class="channel__name channel__name--static" { (d.other_name) }
                        p class="channel__topic channel__topic--static" { "Direct conversation. Only the two of you can read it." }
                    }
                }
                None => {
                    div class="channel__hash" aria-hidden="true" { (icon("hash")) }
                    div class="channel__heading" {
                        textarea class="channel__name" rows="1" data-title-input data-id=(node.id)
                            aria-label="Channel name" placeholder="channel-name" spellcheck="false"
                            readonly[!can_write] maxlength="80" { (c.channel.name) }
                        div class="channel__sub" {
                            @if can_write {
                                input class="channel__topic" type="text" value=(c.channel.topic)
                                    placeholder="Add a topic" aria-label="Topic" maxlength="250"
                                    data-topic-input data-id=(node.id);
                            } @else if !c.channel.topic.is_empty() {
                                span class="channel__topic channel__topic--static" { (c.channel.topic) }
                            }
                            span class="channel__members" title="People who can read this channel" {
                                (icon_class("users", "icon icon--sm"))
                                (count_label(c.members.max(0) as usize, "member"))
                            }
                            (super::node::tag_line(node))
                        }
                    }
                }
            }
        }
    };
    let body = html! {
        div class="channel" data-channel=(node.id)
            data-last-read=[c.last_read.map(iso)] data-open-thread=[c.thread.map(|t| t.to_string())] {
            (header)
            (mv::list_and_composer(Kind::Channel, node.id, messages, more, refs, viewer))
        }
    };
    let crumbs_el = match c.direct {
        Some(d) => html! {
            nav aria-label="Breadcrumb" class="truncate" {
                ol class="breadcrumb" {
                    li { span class="faint" { "Direct messages" } }
                    li { span aria-current="page" { (icon("at-sign")) span class="truncate" { (d.other_name) } } }
                }
            }
        },
        None => layout::breadcrumb(c.crumbs),
    };
    let page = layout::page(
        PageAttrs {
            kind: "channel",
            node: Some(node.id),
            path: if c.direct.is_some() {
                vec![node.id]
            } else {
                path_ids(c.crumbs)
            },
            scopes: [
                Some(node.id),
                node.container_id.filter(|_| c.direct.is_none()),
            ]
            .into_iter()
            .flatten()
            .collect(),
            rights: node.rights,
        },
        layout::topbar(
            crumbs_el,
            html! { @if c.direct.is_none() { (node_actions(node, &[], false)) } },
        ),
        body,
    );
    layout::app(frame, &title, page)
}

/// The thread of a message, for the side panel: the message, then its replies.
pub fn thread_panel(
    root: &Message,
    channel: Uuid,
    replies: &[Message],
    more: bool,
    refs: &Refs,
    viewer: Viewer,
) -> Markup {
    // The first message is shown as it is in the channel, without the thread tools.
    let root_viewer = Viewer {
        threads: false,
        ..viewer
    };
    html! {
        aside class="panel panel--thread" role="dialog" aria-label="Thread" data-thread=(root.id) data-thread-channel=(channel) {
            div class="panel__header" {
                button type="button" class="icon-btn" data-close-panel aria-label="Close thread" data-tooltip="Close" {
                    (icon("x"))
                }
                span class="panel__title" { "Thread" }
            }
            div class="panel__body panel__body--flush thread" {
                div class="thread__root msg-list" data-thread-root {
                    (mv::message(root, refs, root_viewer))
                }
                (mv::list_and_composer(Kind::Thread, root.id, replies, more, refs, viewer))
            }
        }
    }
}

/// The "Direct messages" section below the tree.
pub fn directs(list: &[Direct], current: Option<Uuid>) -> Markup {
    html! {
        div id="dm-root" {
            div class="sidebar__label sidebar__label--action" {
                span { "Direct messages" }
                button type="button" class="icon-btn icon-btn--xs" aria-label="New direct message"
                    data-tooltip="New direct message" data-tooltip-pos="left"
                    hx-get="/ui/dm/new" hx-target="#dialog-root" hx-swap="innerHTML" {
                    (icon("plus"))
                }
            }
            ul class="dm-list" aria-label="Direct messages" {
                @for d in list {
                    @let is_current = current == Some(d.channel_id);
                    li class="dm-item" data-channel=(d.channel_id) {
                        a class={"dm-link" @if is_current { " is-current" }} href={"/c/" (d.channel_id)}
                            aria-current=[is_current.then_some("page")] {
                            (avatar(d.other_id, &d.other_name, "sm"))
                            span class="tree-title" { (d.other_name) }
                        }
                    }
                }
            }
            @if list.is_empty() {
                div class="tree-empty" { "No conversations yet" }
            }
        }
    }
}

/// Where the section loads itself (and its loading state).
pub fn directs_placeholder(current: Option<Uuid>) -> Markup {
    html! {
        div id="dm-root" hx-get={"/ui/dm" (current.map(|c| format!("?current={c}")).unwrap_or_default())}
            hx-trigger="load" hx-target="this" hx-swap="outerHTML" {
            div class="sidebar__label" { "Direct messages" }
            (super::skeleton_rows(2))
        }
    }
}

/// The dialog that starts a direct conversation.
pub fn direct_dialog(people: &[(Uuid, String)]) -> Markup {
    html! {
        dialog class="dialog" data-dialog aria-labelledby="dm-title" {
            div class="dialog__header" {
                h2 class="dialog__title" id="dm-title" { "New direct message" }
                button type="button" class="icon-btn" data-close aria-label="Close" { (icon("x")) }
            }
            div class="dialog__body" {
                @if people.is_empty() {
                    (empty_state("users", "Nobody else is here yet", "Direct messages need a second person in the workspace.", None))
                } @else {
                    div class="picker-search" {
                        (icon("search"))
                        input class="input input--bare" type="search" placeholder="Find a person"
                            data-picker-filter aria-label="Find a person" autofocus;
                    }
                    div class="picker" {
                        ul class="picker-list" {
                            @for (id, name) in people {
                                li class="picker-item" data-title=(name.to_lowercase()) {
                                    button type="button" class="picker-row" hx-post={"/ui/dm/" (id)} hx-swap="none" {
                                        (avatar(*id, name, "sm"))
                                        span class="truncate" { (name) }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}
