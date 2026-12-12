//! Reusable fragments: the sidebar tree, node menus.

use super::layout::display_title;
use super::{facet_icon_name, icon, node_url, skeleton_rows};
use crate::model::nodes::TreeNode;
use maud::{Markup, html};
use std::collections::HashMap;
use uuid::Uuid;

/// The whole sidebar tree: root spaces, then objects shared from unreadable places.
/// `expanded` holds the children of every node to render open.
pub fn tree(
    roots: &[TreeNode],
    orphans: &[TreeNode],
    expanded: &HashMap<Uuid, Vec<TreeNode>>,
    current: Option<Uuid>,
    is_master: bool,
) -> Markup {
    html! {
        div id="tree-root" data-current=[current.map(|c| c.to_string())] {
            div class="sidebar__label sidebar__label--action" {
                span { "Workspace" }
                @if is_master {
                    button type="button" class="icon-btn icon-btn--xs" aria-label="New top-level space"
                        data-tooltip="New top-level space" data-tooltip-pos="left"
                        hx-post="/ui/nodes" hx-vals="{\"container\":\"root\",\"facet\":\"space\"}" hx-swap="none" {
                        (icon("plus"))
                    }
                }
            }
            ul class="tree" role="tree" aria-label="Workspace" data-container="root" {
                @for n in roots { (tree_item(n, 0, expanded, current)) }
            }
            @if roots.is_empty() {
                div class="tree-empty" { "No spaces you can open" }
            }
            @if !orphans.is_empty() {
                div class="sidebar__label" { "Shared with you" }
                ul class="tree" role="tree" aria-label="Shared with you" data-container="shared" {
                    @for n in orphans { (tree_item(n, 0, expanded, current)) }
                }
            }
        }
    }
}

pub fn tree_item(
    n: &TreeNode,
    depth: usize,
    expanded: &HashMap<Uuid, Vec<TreeNode>>,
    current: Option<Uuid>,
) -> Markup {
    let open = expanded.get(&n.id);
    let is_current = current == Some(n.id);
    let can_write = n.rights & 4 != 0;
    let expandable = n.facet != "datatable" && n.has_children;
    let title = display_title(&n.title);
    html! {
        li class="tree-item" role="treeitem" data-id=(n.id) data-facet=(n.facet)
            data-container=[n.container_id.map(|c| c.to_string())] data-rights=(n.rights)
            data-position=(n.position) data-movable[can_write]
            aria-expanded=[expandable.then_some(if open.is_some() { "true" } else { "false" })]
            style={"--depth:" (depth)} {
            div class={"tree-row" @if is_current { " is-current" }} {
                @if expandable {
                    button type="button" class="tree-toggle" data-action="tree-toggle" tabindex="-1"
                        aria-label={"Expand " (title)} {
                        (icon("chevron-right"))
                    }
                } @else {
                    span class="tree-toggle tree-toggle--leaf" aria-hidden="true" {}
                }
                a class="tree-link" href=(node_url(&n.facet, n.id)) aria-current=[is_current.then_some("page")] {
                    (icon(facet_icon_name(&n.facet)))
                    span class="tree-title" data-title-of=(n.id) { (title) }
                }
                div class="tree-actions" {
                    @if can_write && n.facet != "datatable" && n.facet != "channel" {
                        div class="menu-anchor" {
                            button type="button" class="icon-btn icon-btn--xs" data-menu-trigger
                                aria-haspopup="menu" aria-expanded="false" aria-label={"Add inside " (title)} {
                                (icon("plus"))
                            }
                            (create_menu(n.id, &n.facet))
                        }
                    }
                    div class="menu-anchor" {
                        button type="button" class="icon-btn icon-btn--xs" data-menu-trigger
                            aria-haspopup="menu" aria-expanded="false" aria-label={"More actions for " (title)} {
                            (icon("ellipsis"))
                        }
                        (node_menu(n.id, &n.facet, n.rights, n.container_id.is_none(), true))
                    }
                }
            }
            ul class="tree-children" role="group" {
                @if let Some(children) = open {
                    @for c in children { (tree_item(c, depth + 1, expanded, current)) }
                    @if children.is_empty() {
                        li class="tree-empty" style={"--depth:" (depth + 1)} { "No pages inside" }
                    }
                }
            }
        }
    }
}

/// Children of one node, for lazy loading in the sidebar.
pub fn tree_children(children: &[TreeNode], depth: usize) -> Markup {
    let none = HashMap::new();
    html! {
        @for c in children { (tree_item(c, depth, &none, None)) }
        @if children.is_empty() {
            li class="tree-empty" style={"--depth:" (depth)} { "No pages inside" }
        }
    }
}

pub fn tree_loading(depth: usize) -> Markup {
    html! { li class="tree-skeleton" style={"--depth:" (depth)} { (skeleton_rows(2)) } }
}

/// What can be created inside a container of the given facet: (facet, label, icon).
/// Channels live in spaces only.
pub fn creatable(container_facet: &str) -> Vec<(&'static str, &'static str, &'static str)> {
    let mut kinds = vec![
        ("document", "New document", "file-text"),
        ("datatable", "New table", "table-2"),
    ];
    if container_facet == "space" {
        kinds.push(("channel", "New channel", "hash"));
    }
    kinds.push(("space", "New space", "folder"));
    kinds
}

/// "New document / table / channel / space" inside a container.
pub fn create_menu(container: Uuid, container_facet: &str) -> Markup {
    html! {
        div class="menu" role="menu" hidden {
            @for (facet, label, ic) in creatable(container_facet) {
                button type="button" class="menu-item" role="menuitem"
                    hx-post="/ui/nodes" hx-target="this" hx-swap="none"
                    hx-vals={"{\"container\":\"" (container) "\",\"facet\":\"" (facet) "\"}"} {
                    (icon(ic)) (label)
                }
            }
            @if container_facet == "space" {
                button type="button" class="menu-item" role="menuitem" data-new-ticket=(container) {
                    (icon("ticket")) "New ticket"
                }
            }
            div class="menu-sep" {}
            (from_template(container, "menu-item"))
        }
    }
}

/// "From template…": opens the gallery for a container.
pub fn from_template(container: Uuid, class: &str) -> Markup {
    html! {
        button type="button" class=(class) role=[(class == "menu-item").then_some("menuitem")]
            data-from-template
            hx-get={"/ui/templates?container=" (container)} hx-target="#dialog-root" hx-swap="innerHTML" {
            (icon("layout-template")) "From template…"
        }
    }
}

/// The "⋯" menu of a node (sidebar and top bar).
pub fn node_menu(id: Uuid, facet: &str, rights: i32, is_root: bool, in_tree: bool) -> Markup {
    let can_write = rights & 4 != 0;
    html! {
        div class="menu" role="menu" hidden {
            @if in_tree && can_write {
                button type="button" class="menu-item" role="menuitem" data-action="rename" data-id=(id) {
                    (icon("pencil")) "Rename"
                }
            }
            @if !in_tree {
                button type="button" class="menu-item" role="menuitem"
                    hx-get={"/ui/activity/" (id)} hx-target="#panel-root" hx-swap="innerHTML" {
                    (icon("history")) "Activity"
                }
            }
            @if !in_tree && matches!(facet, "document" | "row") {
                button type="button" class="menu-item" role="menuitem" data-derive="ticket"
                    hx-get={"/ui/derive/" (id) "?to=ticket"} hx-target="#dialog-root" hx-swap="innerHTML" {
                    (icon("ticket")) "Make a ticket from this"
                }
            }
            @if !in_tree && facet == "ticket" {
                button type="button" class="menu-item" role="menuitem" data-derive="document"
                    hx-get={"/ui/derive/" (id) "?to=document"} hx-target="#dialog-root" hx-swap="innerHTML" {
                    (icon("file-plus")) "Make a document from this"
                }
            }
            @if facet == "space" && rights & 8 != 0 {
                button type="button" class="menu-item" role="menuitem"
                    hx-get={"/ui/space-workflows/" (id)} hx-target="#dialog-root" hx-swap="innerHTML" {
                    (icon("workflow")) "Workflows in this space"
                }
            }
            @if can_write && !is_root && !matches!(facet, "row" | "ticket") {
                button type="button" class="menu-item" role="menuitem"
                    hx-get={"/ui/move/" (id)} hx-target="#dialog-root" hx-swap="innerHTML" {
                    (icon("folder-input")) "Move to…"
                }
            }
            @if matches!(facet, "document" | "datatable" | "space") {
                @if can_write && !is_root {
                    button type="button" class="menu-item" role="menuitem" data-duplicate
                        hx-post={"/ui/nodes/" (id) "/duplicate"} hx-swap="none" {
                        (icon("copy")) "Duplicate"
                    }
                }
                @if can_write {
                    button type="button" class="menu-item" role="menuitem" data-save-template
                        hx-get={"/ui/templates/save/" (id)} hx-target="#dialog-root" hx-swap="innerHTML" {
                        (icon("layout-template")) "Save as template"
                    }
                }
            }
            @if in_tree {
                button type="button" class="menu-item" role="menuitem"
                    hx-get={"/ui/share/" (id)} hx-target="#dialog-root" hx-swap="innerHTML" {
                    (icon("share-2")) "Share"
                }
            }
            @if can_write && !is_root {
                div class="menu-sep" {}
                button type="button" class="menu-item menu-item--danger" role="menuitem"
                    data-action="delete" data-id=(id) {
                    (icon("trash-2")) "Delete"
                }
            }
        }
    }
}

/// "Linked from": what refers to this object, grouped by the kind of link. Nothing at all
/// when nothing does.
pub fn linked_from(groups: &[crate::model::refs::Links]) -> Markup {
    html! {
        @if !groups.is_empty() {
            section class="linked" aria-label="Linked from" data-linked {
                h2 class="section__title" { (icon("link-2")) "Linked from" }
                @for g in groups {
                    div class="linked__group" data-kind=(g.kind) {
                        h3 class="linked__kind" {
                            (match g.kind {
                                "mention" => "Mentioned in",
                                "embed" => "Embedded in",
                                "relation" => "Related rows",
                                "derived" => "Made from this",
                                _ => "Made from",
                            })
                        }
                        ul class="linked__list" {
                            @for r in &g.items {
                                li {
                                    a class="ref-chip" href=[r.url.as_deref()] {
                                        (super::icon_class(super::messages::ref_icon(&r.facet), "icon icon--sm"))
                                        span class="truncate" { (display_title(&r.title)) }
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
