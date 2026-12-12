//! Server-rendered HTML (maud): the layout and the components every page reuses.

pub mod account;
pub mod admin;
pub mod channel;
pub mod derive;
pub mod files;
pub mod inbox;
pub mod layout;
pub mod message_html;
pub mod messages;
pub mod node;
pub mod pages;
pub mod parts;
pub mod search;
pub mod share;
pub mod table;
pub mod tags;
pub mod templates;
pub mod text;
pub mod tickets;
pub mod viewbar;
pub mod workflows;

pub use text::{absolute_date, color_index, count_label, initials, iso};

use maud::{Markup, PreEscaped, html};
use time::OffsetDateTime;
use uuid::Uuid;

/// An icon from `web/icons` (Lucide). Unknown names render nothing.
pub fn icon(name: &str) -> Markup {
    icon_class(name, "icon")
}

pub fn icon_class(name: &str, class: &str) -> Markup {
    match crate::assets::icon_body(name) {
        Some(body) => html! {
            svg class=(class) xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24" fill="none"
                stroke="currentColor" stroke-width="2" stroke-linecap="round" stroke-linejoin="round"
                aria-hidden="true" focusable="false" {
                (PreEscaped(body))
            }
        },
        None => html! {},
    }
}

/// The icon of a facet.
pub fn facet_icon_name(facet: &str) -> &'static str {
    match facet {
        "space" => "folder",
        "document" => "file-text",
        "datatable" => "table-2",
        "principal" => "user",
        "channel" => "hash",
        "ticket" => "ticket",
        "file" => "file",
        "view" => "layout-grid",
        "message" => "message-square",
        "tag" => "tag",
        "template" => "layout-template",
        _ => "list",
    }
}

pub fn facet_label(facet: &str) -> &'static str {
    match facet {
        "space" => "Space",
        "document" => "Document",
        "datatable" => "Table",
        "principal" => "Person",
        "channel" => "Channel",
        "ticket" => "Ticket",
        "file" => "File",
        "view" => "View",
        "message" => "Message",
        "tag" => "Tag",
        "template" => "Template",
        _ => "Row",
    }
}

/// The page URL of a navigation node.
pub fn node_url(facet: &str, id: Uuid) -> String {
    match facet {
        "space" => format!("/s/{id}"),
        "document" => format!("/d/{id}"),
        "datatable" => format!("/t/{id}"),
        other => crate::model::refs::url_of(other, id).unwrap_or_else(|| "/".into()),
    }
}

pub fn avatar(id: Uuid, name: &str, size: &str) -> Markup {
    let class = match size {
        "sm" => "avatar avatar--sm",
        "lg" => "avatar avatar--lg",
        _ => "avatar",
    };
    html! {
        span class=(class) data-color=(color_index(id)) title=(name) aria-hidden="true" { (initials(name)) }
    }
}

pub fn group_avatar(id: Uuid, name: &str) -> Markup {
    html! {
        span class="avatar avatar--group" data-color=(color_index(id)) title=(name) aria-hidden="true" {
            (icon_class("users", "icon icon--sm"))
        }
    }
}

/// A workflow state badge. `category` is open, active or done.
/// The colour of an option as a value of `data-color`: one of the known ones, else gray.
pub fn choice_color(color: &str) -> &'static str {
    crate::model::rowsql::CHOICE_COLORS
        .iter()
        .find(|c| **c == color)
        .copied()
        .unwrap_or("gray")
}

/// An option of a choice column as a chip in its colour.
pub fn choice_chip(label: &str, color: &str) -> Markup {
    html! { span class="chip chip--tag" data-color=(choice_color(color)) { (label) } }
}

pub fn state_badge(name: &str, category: &str) -> Markup {
    html! { span class={"badge badge--" (category)} { (name) } }
}

pub fn empty_state(icon_name: &str, title: &str, text: &str, action: Option<Markup>) -> Markup {
    html! {
        div class="empty" {
            div class="empty__icon" { (icon(icon_name)) }
            div class="empty__title" { (title) }
            @if !text.is_empty() { p class="empty__text" { (text) } }
            @if let Some(a) = action { div class="empty__action" { (a) } }
        }
    }
}

/// Skeleton rows for a tree or list that is loading.
pub fn skeleton_rows(n: usize) -> Markup {
    html! {
        @for i in 0..n {
            div class="skeleton-row" aria-hidden="true" {
                span class="skeleton skeleton--icon" {}
                span class="skeleton" style={"width:" (45 + (i * 17) % 40) "%"} {}
            }
        }
    }
}

/// "2 minutes ago", "yesterday", "12 Mar 2026".
pub fn relative_time(t: OffsetDateTime) -> String {
    text::relative_time_at(t, OffsetDateTime::now_utc())
}

/// A `<time>` element with a relative label; `web/app.ts` keeps it fresh.
pub fn time_ago(t: OffsetDateTime) -> Markup {
    html! { time datetime=(iso(t)) data-relative title=(absolute_date(t)) { (relative_time(t)) } }
}
