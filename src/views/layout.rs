//! The HTML document, the application frame (sidebar, top bar) and the auth frame.

use super::{avatar, facet_icon_name, icon, icon_class, node_url, skeleton_rows};
use crate::assets;
use crate::auth::CurrentUser;
use crate::model::nodes::Crumb;
use maud::{DOCTYPE, Markup, html};
use uuid::Uuid;

const FAVICON: &str = "data:image/svg+xml,%3Csvg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 32 32'%3E%3Crect width='32' height='32' rx='7' fill='%231f2328'/%3E%3Ctext x='16' y='22' text-anchor='middle' font-family='system-ui,sans-serif' font-size='17' font-weight='700' fill='%23fff'%3EF%3C/text%3E%3C/svg%3E";

/// The full HTML document. A page made for a signed-in principal states it in its head
/// (implementation3.md section 1.2); the shell compares it with what later answers state.
pub fn document(title: &str, principal: Option<Uuid>, body: Markup) -> Markup {
    html! {
        (DOCTYPE)
        html lang="en" {
            head {
                meta charset="utf-8";
                meta name="viewport" content="width=device-width, initial-scale=1";
                meta name="color-scheme" content="light dark";
                @if let Some(p) = principal {
                    meta name=(crate::auth::rules::PRINCIPAL_META) content=(p);
                }
                title { (title) " · Facets" }
                link rel="icon" href=(FAVICON);
                // Applies the theme and sidebar state before the first paint.
                script src=(assets::url("theme.js")) {}
                link rel="stylesheet" href=(assets::url("app.css"));
                script type="module" src=(assets::url("app.js")) {}
            }
            (body)
        }
    }
}

/// What a page shows in the application frame.
pub struct Frame<'a> {
    pub user: &'a CurrentUser,
    /// The rendered sidebar tree; None renders a loader that fetches it.
    pub tree: Option<Markup>,
    /// The current node, highlighted in the sidebar.
    pub current: Option<Uuid>,
    /// Whether the request is an htmx navigation that only swaps `#page`.
    pub partial: bool,
}

/// A page inside the application frame. `page` must be the `#page` element (see [`page`]).
pub fn app(frame: Frame<'_>, title: &str, page_el: Markup) -> Markup {
    if frame.partial {
        return html! { title { (title) " · Facets" } (page_el) };
    }
    document(
        title,
        Some(frame.user.id),
        html! {
            body class="app" data-user=(frame.user.id) data-user-name=(frame.user.name) hx-boost="true" hx-target="#page" hx-swap="outerHTML" {
                a class="sr-only" href="#main" { "Skip to content" }
                div class="app-frame" id="app" {
                    (sidebar(frame.user, frame.tree, frame.current))
                    div class="sidebar-scrim" data-action="close-drawer" {}
                    main class="main" id="main" { (page_el) }
                }
                div id="dialog-root" {}
                div id="panel-root" {}
                div class="toasts" id="toasts" role="status" aria-live="polite" {}
                div class="offline-bar" id="offline-bar" hidden role="alert" {
                    (icon_class("wifi-off", "icon icon--sm")) "Reconnecting…"
                }
            }
        },
    )
}

/// Attributes of the `#page` element, read by `web/app.ts`.
#[derive(Default)]
pub struct PageAttrs {
    /// page kind: space, document, table, row, trash, search, account, admin, error
    pub kind: &'static str,
    pub node: Option<Uuid>,
    /// Ancestors and self, root first (expanded in the sidebar).
    pub path: Vec<Uuid>,
    /// Live-update scopes the page subscribes to.
    pub scopes: Vec<Uuid>,
    /// The caller's rights on the node.
    pub rights: i32,
}

pub fn page(attrs: PageAttrs, topbar_el: Markup, body: Markup) -> Markup {
    let join = |v: &[Uuid]| {
        v.iter()
            .map(|u| u.to_string())
            .collect::<Vec<_>>()
            .join(",")
    };
    html! {
        div class="page" id="page" data-kind=(attrs.kind)
            data-node=[attrs.node.map(|n| n.to_string())]
            data-path=(join(&attrs.path)) data-scopes=(join(&attrs.scopes))
            data-rights=(attrs.rights) {
            (topbar_el)
            div class="scroll" id="scroll" { (body) }
        }
    }
}

/// The top bar: breadcrumb on the left, page actions on the right.
pub fn topbar(crumbs: Markup, right: Markup) -> Markup {
    html! {
        header class="topbar" {
            div class="topbar__left" {
                button type="button" class="icon-btn topbar__drawer" data-action="open-drawer" aria-label="Open sidebar" {
                    (icon("menu"))
                }
                button type="button" class="icon-btn topbar__expand" data-action="toggle-sidebar"
                    aria-label="Show sidebar" data-tooltip="Show sidebar" {
                    (icon("panel-left"))
                }
                (crumbs)
            }
            div class="topbar__right" { (right) }
        }
    }
}

/// Breadcrumb from `node_path`; middle items collapse to "…" when the path is long.
pub fn breadcrumb(crumbs: &[Crumb]) -> Markup {
    let n = crumbs.len();
    let collapse = n > 4;
    html! {
        nav aria-label="Breadcrumb" class="truncate" {
            ol class="breadcrumb" {
                @for (i, c) in crumbs.iter().enumerate() {
                    @let last = i + 1 == n;
                    @if collapse && i > 0 && i < n - 2 {
                        @if i == 1 { li { span class="faint" title="More" { "…" } } }
                    } @else {
                        li {
                            @if last {
                                span aria-current="page" data-crumb=(c.id) {
                                    (icon(facet_icon_name(&c.facet)))
                                    span class="truncate" data-title-of=(c.id) { (display_title(&c.title)) }
                                }
                            } @else {
                                a href=(node_url(&c.facet, c.id)) {
                                    span class="truncate" data-title-of=(c.id) { (display_title(&c.title)) }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// A simple one-item breadcrumb for pages that are not nodes.
pub fn crumb_label(icon_name: &str, label: &str) -> Markup {
    html! {
        nav aria-label="Breadcrumb" {
            ol class="breadcrumb" {
                li { span aria-current="page" { (icon(icon_name)) span { (label) } } }
            }
        }
    }
}

pub use super::text::display_title;

fn sidebar(user: &CurrentUser, tree: Option<Markup>, current: Option<Uuid>) -> Markup {
    html! {
        aside class="sidebar" id="sidebar" aria-label="Sidebar" {
            div class="sidebar__header" {
                a class="brand" href="/" {
                    span class="brand__mark" aria-hidden="true" { "F" }
                    span { "Facets" }
                }
                button type="button" class="icon-btn sidebar__collapse" data-action="toggle-sidebar"
                    aria-label="Hide sidebar" data-tooltip="Hide sidebar" data-shortcut="Ctrl+\\" {
                    (icon("chevrons-left"))
                }
            }
            button type="button" class="sidebar__search" data-action="palette" aria-keyshortcuts="Control+K" {
                (icon("search")) span { "Search" } kbd data-mod-key { "Ctrl K" }
            }
            div class="sidebar__links" {
                a class="sidebar-link" href="/inbox" data-nav="inbox" {
                    (icon("bell")) span { "Inbox" }
                }
                a class="sidebar-link" href="/my/tickets" data-nav="my-tickets" {
                    (icon("ticket")) span { "My tickets" }
                }
            }
            nav class="sidebar__nav" id="sidebar-nav" aria-label="Pages" {
                @match tree {
                    Some(t) => (t),
                    None => div id="tree-root" hx-get={"/ui/tree/root" (current.map(|c| format!("?current={c}")).unwrap_or_default())}
                        hx-trigger="load" hx-target="this" hx-swap="outerHTML" {
                        (skeleton_rows(5))
                    },
                }
                (super::channel::directs_placeholder(current))
            }
            div class="sidebar__footer" {
                a class="sidebar-link" href="/trash" data-nav="trash" {
                    (icon("trash-2")) span { "Trash" }
                }
                div class="menu-anchor" {
                    button type="button" class="user-button" data-menu-trigger aria-haspopup="menu" aria-expanded="false" {
                        (avatar(user.id, &user.name, ""))
                        span class="user-button__name" { (user.name) }
                        (icon("chevron-down"))
                    }
                    div class="menu" role="menu" hidden data-placement="top" {
                        div class="menu-label" { "Signed in as " (user.name) }
                        a class="menu-item" role="menuitem" href="/account" { (icon("user")) "Account" }
                        @if user.is_master {
                            a class="menu-item" role="menuitem" href="/admin/users" { (icon("users")) "Users and groups" }
                            a class="menu-item" role="menuitem" href="/admin/workflows" { (icon("workflow")) "Workflows" }
                        }
                        div class="menu-sep" {}
                        div class="menu-label" { "Theme" }
                        button type="button" class="menu-item" role="menuitemradio" data-theme-choice="system" { (icon("monitor")) "System" }
                        button type="button" class="menu-item" role="menuitemradio" data-theme-choice="light" { (icon("sun")) "Light" }
                        button type="button" class="menu-item" role="menuitemradio" data-theme-choice="dark" { (icon("moon")) "Dark" }
                        div class="menu-sep" {}
                        form method="post" action="/logout" hx-boost="false" {
                            button type="submit" class="menu-item" role="menuitem" { (icon("log-out")) "Sign out" }
                        }
                    }
                }
            }
        }
    }
}

/// The frame of the login page.
pub fn auth_page(title: &str, body: Markup) -> Markup {
    document(
        title,
        None,
        html! {
            body class="auth" {
                main class="auth__card" {
                    div class="auth__brand" {
                        span class="brand__mark" aria-hidden="true" { "F" }
                        span { "Facets" }
                    }
                    (body)
                }
            }
        },
    )
}
