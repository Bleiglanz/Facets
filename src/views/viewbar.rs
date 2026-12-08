//! The views of a row source: the tabs above a table and in a space's Tickets tab, and the
//! element a view is mounted in.

use super::icon;
use crate::model::views::View;
use maud::{Markup, html};
use serde_json::Value;
use uuid::Uuid;

pub fn renderer_icon(renderer: &str) -> &'static str {
    match renderer {
        "board" => "square-kanban",
        "calendar" => "calendar-days",
        "chart" => "chart-column",
        _ => "table-2",
    }
}

/// What is shown: one of the built-in, unsaved defaults, or a saved view.
pub struct Shown<'a> {
    pub source: Uuid,
    pub tickets: bool,
    /// The rights on the source.
    pub rights: i32,
    pub saved: &'a [View],
    /// The saved view that is open, if one is.
    pub view: Option<&'a View>,
    /// Otherwise the built-in view: "grid" or "board".
    pub builtin: &'static str,
    pub incomplete: bool,
}

impl Shown<'_> {
    fn href(&self, key: Option<&str>) -> String {
        match (self.tickets, key) {
            (true, None) => format!("/s/{}?tab=tickets", self.source),
            (true, Some(k)) => format!("/s/{}?tab=tickets&view={k}", self.source),
            (false, None) => format!("/t/{}", self.source),
            (false, Some(k)) => format!("/t/{}?view={k}", self.source),
        }
    }

    pub fn renderer(&self) -> &str {
        match self.view {
            Some(v) => &v.renderer,
            None => self.builtin,
        }
    }
}

/// The view tabs, "+", and the actions of the open view.
pub fn bar(s: &Shown<'_>, extra: Markup) -> Markup {
    let can_add = s.rights & 4 != 0;
    let on = |b: &str| s.view.is_none() && s.builtin == b;
    html! {
        div class="viewbar" data-viewbar=(s.source) {
            nav class="subtabs" aria-label="Views" {
                @if s.tickets {
                    a class="subtab" href=(s.href(None)) aria-current=[on("board").then_some("page")] {
                        (icon("square-kanban")) "Board"
                    }
                    a class="subtab" href=(s.href(Some("grid"))) aria-current=[on("grid").then_some("page")] {
                        (icon("table-2")) "All tickets"
                    }
                } @else {
                    a class="subtab" href=(s.href(None)) aria-current=[on("grid").then_some("page")] {
                        (icon("table-2")) "All rows"
                    }
                }
                @for v in s.saved {
                    @let current = s.view.is_some_and(|c| c.id == v.id);
                    a class="subtab" href=(s.href(Some(&v.id.to_string()))) data-view-tab=(v.id)
                        aria-current=[current.then_some("page")] {
                        (icon(renderer_icon(&v.renderer))) span class="truncate" { (v.name) }
                    }
                }
                @if can_add {
                    button type="button" class="icon-btn icon-btn--sm" data-add-view=(s.source)
                        aria-label="Add a view" title="Add a view" { (icon("plus")) }
                }
            }
            div class="viewbar__actions" {
                // Shown by the client when the working state differs from the stored one.
                @if let Some(v) = s.view {
                    @if v.rights & 4 != 0 {
                        button type="button" class="btn btn--secondary btn--sm" data-view-save=(v.id) hidden {
                            (icon("save")) span class="btn__label" { "Save" }
                        }
                        button type="button" class="icon-btn icon-btn--sm" data-menu-trigger aria-haspopup="menu"
                            aria-expanded="false" aria-label="View options" title="View options" { (icon("ellipsis")) }
                        div class="menu" role="menu" hidden {
                            button type="button" class="menu-item" role="menuitem" data-view-rename=(v.id) data-name=(v.name) {
                                (icon("pencil")) "Rename"
                            }
                            button type="button" class="menu-item menu-item--danger" role="menuitem"
                                data-view-delete=(v.id) data-name=(v.name) data-back=(s.href(None)) {
                                (icon("trash-2")) "Delete view"
                            }
                        }
                    }
                } @else if can_add {
                    button type="button" class="btn btn--secondary btn--sm" data-view-save-as=(s.source) hidden {
                        (icon("save")) span class="btn__label" { "Save as view" }
                    }
                }
                (extra)
            }
        }
    }
}

fn skeleton(label: &str) -> Markup {
    html! {
        div class="grid-loading" aria-busy="true" aria-label=(label) {
            @for i in 0..6usize {
                span class="skeleton" style={"opacity:" (1.0 - i as f32 * 0.13)} {}
            }
        }
    }
}

/// The element the view is mounted in. A grid is the table island; the other renderers
/// are the view island.
pub fn host(s: &Shown<'_>) -> Markup {
    let empty = Value::Object(Default::default());
    let config = s.view.map(|v| &v.config).unwrap_or(&empty).to_string();
    let id = s.view.map(|v| v.id.to_string());
    let label = if s.tickets {
        "Loading tickets"
    } else {
        "Loading rows"
    };
    let incomplete = if s.incomplete { "true" } else { "false" };
    html! {
        @if s.renderer() == "grid" {
            div class="grid-host" data-grid data-table=(s.source) data-rights=(s.rights) data-incomplete=(incomplete)
                data-view-id=[id.as_deref()] data-config=[s.view.map(|_| config.as_str())] {
                (skeleton(label))
            }
        } @else {
            div class="view-host" data-view data-source=(s.source) data-renderer=(s.renderer())
                data-view-id=[id.as_deref()] data-config=(config) {
                (skeleton(label))
            }
        }
    }
}
