//! The dialog of "Make an X from this": it asks where the new object goes.

use super::layout::display_title;
use super::{empty_state, facet_icon_name, icon};
use crate::model::nodes::Place;
use maud::{Markup, html};
use std::collections::{HashMap, HashSet};
use uuid::Uuid;

fn item(p: &Place, depth: usize, by_parent: &HashMap<Option<Uuid>, Vec<&Place>>) -> Markup {
    html! {
        li class="picker-item" style={"--depth:" (depth)} data-title=(p.title.to_lowercase()) {
            button type="submit" class="picker-row" name="container" value=(p.id)
                disabled[!p.writable] title=[(!p.writable).then_some("No permission")] {
                (icon(facet_icon_name(&p.facet)))
                span class="truncate" { (display_title(&p.title)) }
                @if !p.writable { span class="picker-reason" { "No permission" } }
            }
            @if let Some(children) = by_parent.get(&Some(p.id)) {
                ul class="picker-children" {
                    @for c in children { (item(c, depth + 1, by_parent)) }
                }
            }
        }
    }
}

pub fn dialog(source: Uuid, title: &str, to: &str, places: &[Place]) -> Markup {
    let ids: HashSet<Uuid> = places.iter().map(|p| p.id).collect();
    let mut by_parent: HashMap<Option<Uuid>, Vec<&Place>> = HashMap::new();
    for p in places {
        // Places whose container is not listed are shown at the top level.
        by_parent
            .entry(p.container_id.filter(|c| ids.contains(c)))
            .or_default()
            .push(p);
    }
    let (noun, hint) = match to {
        "ticket" => ("ticket", "Find a space"),
        _ => ("document", "Find a space or document"),
    };
    html! {
        dialog class="dialog dialog--wide" data-dialog data-derive-dialog=(to) aria-labelledby="derive-title" {
            div class="dialog__header" {
                h2 class="dialog__title" id="derive-title" {
                    "Make a " (noun) " from “" (display_title(title)) "”"
                }
                button type="button" class="icon-btn" data-close aria-label="Close" { (icon("x")) }
            }
            div class="dialog__body" {
                p class="dialog__hint faint" {
                    "The new " (noun) " gets the title and a copy of the text. Choose where it goes."
                }
                div class="picker-search" {
                    (icon("search"))
                    input class="input input--bare" type="search" placeholder=(hint)
                        data-picker-filter aria-label="Filter" autofocus;
                }
                form class="picker" hx-post={"/ui/derive/" (source)} hx-swap="none" {
                    input type="hidden" name="to" value=(to);
                    ul class="picker-list" {
                        @for p in by_parent.get(&None).map(|v| v.as_slice()).unwrap_or(&[]) {
                            (item(p, 0, &by_parent))
                        }
                    }
                    @if places.is_empty() {
                        (empty_state("folder", "Nowhere to put it", "There are no spaces you can write to.", None))
                    }
                }
            }
        }
    }
}
