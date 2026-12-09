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
pub mod tickets;
pub mod viewbar;
pub mod workflows;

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

/// A stable colour index (0..8) derived from an id; `web/app.ts` computes the same.
pub fn color_index(id: Uuid) -> u8 {
    (id.as_bytes().iter().map(|b| *b as u32).sum::<u32>() % 8) as u8
}

pub fn initials(name: &str) -> String {
    let parts: Vec<&str> = name
        .split(|c: char| c.is_whitespace() || c == '.' || c == '_' || c == '-')
        .filter(|p| !p.is_empty())
        .collect();
    let s: String = match parts.as_slice() {
        [] => "?".into(),
        [one] => one.chars().take(2).collect(),
        [first, .., last] => first.chars().take(1).chain(last.chars().take(1)).collect(),
    };
    s.to_uppercase()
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
    let now = OffsetDateTime::now_utc();
    let secs = (now - t).whole_seconds();
    if secs < 45 {
        return "just now".into();
    }
    let mins = secs / 60;
    if mins < 60 {
        return if mins <= 1 {
            "1 minute ago".into()
        } else {
            format!("{mins} minutes ago")
        };
    }
    let hours = mins / 60;
    if hours < 24 {
        return if hours == 1 {
            "1 hour ago".into()
        } else {
            format!("{hours} hours ago")
        };
    }
    let days = hours / 24;
    if days == 1 {
        return "yesterday".into();
    }
    if days < 7 {
        return format!("{days} days ago");
    }
    absolute_date(t)
}

pub fn absolute_date(t: OffsetDateTime) -> String {
    const MONTHS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{} {} {}",
        t.day(),
        MONTHS[t.month() as usize - 1],
        t.year()
    )
}

pub fn iso(t: OffsetDateTime) -> String {
    t.format(&time::format_description::well_known::Rfc3339)
        .unwrap_or_default()
}

/// A `<time>` element with a relative label; `web/app.ts` keeps it fresh.
pub fn time_ago(t: OffsetDateTime) -> Markup {
    html! { time datetime=(iso(t)) data-relative title=(absolute_date(t)) { (relative_time(t)) } }
}

/// A count with its noun: "1 column", "2 columns".
pub fn count_label(n: usize, one: &str) -> String {
    if n == 1 {
        format!("1 {one}")
    } else {
        format!("{n} {one}s")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn initials_are_short() {
        assert_eq!(initials("ada"), "AD");
        assert_eq!(initials("Ada Lovelace"), "AL");
        assert_eq!(initials("bob.example.x"), "BX");
        assert_eq!(initials(""), "?");
    }

    #[test]
    fn color_index_is_stable() {
        let id = Uuid::from_u128(1);
        assert_eq!(color_index(id), 1);
    }
}
