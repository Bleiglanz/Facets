//! The inbox: what happened that concerns the reader.

use super::layout::{self, Frame, PageAttrs, display_title};
use super::{avatar, count_label, empty_state, icon, icon_class, time_ago};
use crate::model::inbox::Item;
use maud::{Markup, html};
use uuid::Uuid;

/// What the actor did, as the words between their name and the title.
fn action(item: &Item) -> &'static str {
    match (item.kind.as_str(), item.in_thread) {
        ("mention", _) => "mentioned you in",
        ("assigned", _) => "assigned you",
        ("reply", true) => "replied in",
        ("reply", false) => "commented on",
        ("state", _) => "changed the state of",
        _ => "updated",
    }
}

fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "mention" => "at-sign",
        "assigned" => "circle-user",
        "reply" => "message-square",
        "state" => "workflow",
        _ => "bell",
    }
}

/// The list with its header line; replaced as a whole on live updates.
pub fn list(items: &[Item]) -> Markup {
    let unread = items.iter().filter(|i| i.unread).count();
    html! {
        div id="inbox-list" data-inbox-list {
            @if items.is_empty() {
                (empty_state("inbox", "Nothing here yet",
                    "Mentions, assignments, replies and state changes of your tickets appear here.", None))
            } @else {
                div class="inbox__bar" {
                    span class="faint" data-inbox-summary {
                        @if unread == 0 { "Everything is read" } @else { (count_label(unread, "unread notification")) }
                    }
                    button type="button" class="btn btn--subtle btn--sm" disabled[unread == 0]
                        hx-post="/ui/inbox/read-all" hx-target="#inbox-list" hx-swap="outerHTML" {
                        (icon("check-check")) span class="btn__label" { "Mark all read" }
                    }
                }
                ul class="inbox" {
                    @for i in items {
                        li {
                            a class={"inbox-item" @if i.unread { " is-unread" }} href={"/inbox/" (i.id)}
                                hx-boost="false" data-notification=(i.id) data-kind=(i.kind) {
                                span class="inbox-item__dot" aria-hidden="true" {}
                                (avatar(i.actor, &i.actor_name, ""))
                                span class="inbox-item__main" {
                                    span class="inbox-item__line" {
                                        (icon_class(kind_icon(&i.kind), "icon icon--sm"))
                                        span {
                                            strong { (i.actor_name) } " " (action(i)) " "
                                            strong { (display_title(&i.title)) }
                                        }
                                        @if i.unread { span class="sr-only" { " (unread)" } }
                                    }
                                    @if !i.excerpt.is_empty() {
                                        span class="inbox-item__excerpt" { (i.excerpt) }
                                    }
                                }
                                time class="inbox-item__time faint" datetime=(super::iso(i.created_at)) {
                                    (time_ago(i.created_at))
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

pub fn page(frame: Frame<'_>, me: Uuid, items: &[Item]) -> Markup {
    let body = html! {
        div class="content content--doc" {
            header class="page-header" {
                div class="page-icon" { (icon("bell")) }
                h1 class="page-title page-title--static" { "Inbox" }
            }
            (list(items))
        }
    };
    let crumbs = html! {
        nav aria-label="Breadcrumb" class="truncate" {
            ol class="breadcrumb" { li { span aria-current="page" { (icon("bell")) span { "Inbox" } } } }
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "inbox",
            node: None,
            path: vec![],
            // The caller's own principal id: every new notification is announced on it.
            scopes: vec![me],
            rights: 0,
        },
        layout::topbar(crumbs, html! {}),
        body,
    );
    layout::app(frame, "Inbox", page)
}
