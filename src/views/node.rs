//! Pages of navigation nodes: the shared top bar, space, document and trash pages,
//! and the move dialog.

use super::layout::{self, Frame, PageAttrs, display_title};
use super::parts::node_menu;
use super::{empty_state, facet_icon_name, facet_label, icon, node_url, state_badge, time_ago};
use crate::model::nodes::{Child, Crumb, Node, Place, Transition, TrashItem};
use maud::{Markup, html};
use std::collections::HashMap;
use uuid::Uuid;

/// The workflow state badge with a menu of the allowed transitions.
pub fn state_widget(id: Uuid, state: &str, category: &str, transitions: &[Transition]) -> Markup {
    html! {
        div class="menu-anchor" id="state-widget" data-state-of=(id) {
            @if transitions.is_empty() {
                span class={"badge badge--" (category)} title="Workflow state" { (state) }
            } @else {
                button type="button" class={"badge badge--" (category)} data-menu-trigger
                    aria-haspopup="menu" aria-expanded="false" aria-label={"State: " (state) ". Change state"} {
                    (state) (super::icon_class("chevron-down", "icon icon--sm"))
                }
                div class="menu" role="menu" hidden {
                    div class="menu-label" { "Move to" }
                    @for t in transitions {
                        button type="button" class="menu-item" role="menuitem"
                            hx-post={"/ui/nodes/" (id) "/state"} hx-vals=(serde_json::json!({ "state": t.name }).to_string())
                            hx-target="closest [data-state-of]" hx-swap="outerHTML" {
                            (state_badge(&t.name, &t.category))
                        }
                    }
                }
            }
        }
    }
}

/// The right side of a node's top bar: presence, state, Share, more.
pub fn node_actions(node: &Node, transitions: &[Transition], presence: bool) -> Markup {
    html! {
        @if presence { div class="avatar-stack" id="presence" aria-label="People here" {} }
        @if let (Some(s), Some(c)) = (&node.state, &node.state_category) {
            (state_widget(node.id, s, c, transitions))
        }
        button type="button" class="btn btn--subtle btn--sm" hx-get={"/ui/share/" (node.id)}
            hx-target="#dialog-root" hx-swap="innerHTML" {
            (icon("share-2")) span class="btn__label" { "Share" }
        }
        div class="menu-anchor" {
            button type="button" class="icon-btn" data-menu-trigger aria-haspopup="menu"
                aria-expanded="false" aria-label="More actions" {
                (icon("ellipsis"))
            }
            (node_menu(node.id, &node.facet, node.rights, node.container_id.is_none(), false))
        }
    }
}

/// "Created by ada · edited 2 minutes ago".
pub fn meta_line(node: &Node) -> Markup {
    html! {
        div class="page-meta" {
            span { "Created by " (node.creator.as_deref().unwrap_or("someone")) }
            @if let Some(t) = node.changed_at {
                span class="dot" {}
                span { "Edited " @if let Some(by) = &node.changed_by { "by " (by) " " } (time_ago(t)) }
            }
        }
    }
}

/// The tag line of a node's page, under its title.
pub fn tag_line(node: &Node) -> Markup {
    super::tags::line(
        node.id,
        &node.tags,
        crate::model::tags::may_tag(&node.facet, node.rights, false),
    )
}

/// The page title field: editable for writers, saved by a debounced request.
pub fn title_field(node: &Node, placeholder: &str) -> Markup {
    let editable = node.can_write() && !(node.facet == "datatable" && !node.can_admin());
    html! {
        textarea class="page-title" rows="1" data-title-input data-id=(node.id)
            aria-label="Title" placeholder=(placeholder) spellcheck="true"
            readonly[!editable] maxlength="500" { (node.title) }
    }
}

pub fn path_ids(crumbs: &[Crumb]) -> Vec<Uuid> {
    crumbs.iter().map(|c| c.id).collect()
}

pub fn space_page(
    frame: Frame<'_>,
    node: &Node,
    crumbs: &[Crumb],
    children: &[Child],
    transitions: &[Transition],
    tabs: Markup,
    tickets: Option<Markup>,
) -> Markup {
    let count = children.len();
    let body = html! {
        div class="content content--doc" {
            header class="page-header" {
                div class="page-icon" { (icon("folder")) }
                (title_field(node, "Untitled"))
                div class="page-meta" {
                    span { "Space" }
                    span class="dot" {}
                    span { (count) " " @if count == 1 { "page" } @else { "pages" } }
                    @if let Some(t) = node.changed_at { span class="dot" {} span { "Edited " (time_ago(t)) } }
                }
                (tag_line(node))
                @if node.can_write() {
                    div class="page-actions" {
                        @for (facet, label, ic) in super::parts::creatable("space") {
                            button type="button" class="btn btn--secondary btn--sm" hx-post="/ui/nodes"
                                hx-vals={"{\"container\":\"" (node.id) "\",\"facet\":\"" (facet) "\"}"}
                                hx-swap="none" {
                                (icon(ic)) (label)
                            }
                        }
                        button type="button" class="btn btn--secondary btn--sm" data-new-ticket=(node.id) {
                            (icon("ticket")) "New ticket"
                        }
                        (super::parts::from_template(node.id, "btn btn--secondary btn--sm"))
                    }
                }
            }
            (tabs)
            @match tickets {
                Some(t) => (t),
                None => div id="children" { (children_list(node, children)) },
            }
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "space",
            node: Some(node.id),
            path: path_ids(crumbs),
            scopes: vec![node.id],
            rights: node.rights,
        },
        layout::topbar(
            layout::breadcrumb(crumbs),
            node_actions(node, transitions, false),
        ),
        body,
    );
    layout::app(frame, display_title(&node.title), page)
}

pub fn children_list(node: &Node, children: &[Child]) -> Markup {
    html! {
        @if children.is_empty() {
            @let action = node.can_write().then(|| html! {
                button type="button" class="btn btn--primary" hx-post="/ui/nodes"
                    hx-vals={"{\"container\":\"" (node.id) "\",\"facet\":\"document\"}"} hx-swap="none" {
                    (icon("plus")) "New document"
                }
            });
            (empty_state("inbox", "This space is empty",
                if node.can_write() { "Create the first document, table or space here." } else { "Nothing has been added here yet." },
                action))
        } @else {
            h2 class="section__title" { "Pages" }
            ul class="item-list" {
                @for c in children {
                    li {
                        a class="item-row" href=(node_url(&c.facet, c.id)) data-id=(c.id) {
                            span class="item-row__icon" { (icon(facet_icon_name(&c.facet))) }
                            span class="item-row__main" {
                                span class="item-row__title" data-title-of=(c.id) { (display_title(&c.title)) }
                                span class="item-row__sub" { (facet_label(&c.facet)) }
                            }
                            span class="item-row__meta" {
                                @if let (Some(s), Some(cat)) = (&c.state, &c.state_category) { (state_badge(s, cat)) }
                                @if let Some(t) = c.changed_at { span class="hide-narrow" { (time_ago(t)) } }
                            }
                        }
                    }
                }
            }
        }
    }
}

pub fn document_page(
    frame: Frame<'_>,
    node: &Node,
    crumbs: &[Crumb],
    transitions: &[Transition],
    body_column: i32,
    body_text: &str,
    below: Markup,
) -> Markup {
    let body = html! {
        div class="content content--doc document" {
            header class="doc-header" {
                (title_field(node, "Untitled"))
                (meta_line(node))
                (tag_line(node))
            }
            (editor_host(node.id, body_column, node.can_write(), body_text, "Type \"/\" for commands"))
            (below)
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "document",
            node: Some(node.id),
            path: path_ids(crumbs),
            scopes: [Some(node.id), node.container_id]
                .into_iter()
                .flatten()
                .collect(),
            rights: node.rights,
        },
        layout::topbar(
            layout::breadcrumb(crumbs),
            node_actions(node, transitions, true),
        ),
        body,
    );
    layout::app(frame, display_title(&node.title), page)
}

/// Where the collaborative editor mounts. Until it does, the plain-text projection shows.
pub fn editor_host(
    object: Uuid,
    column: i32,
    editable: bool,
    text: &str,
    placeholder: &str,
) -> Markup {
    html! {
        div class="editor-host" data-editor data-object=(object) data-column=(column)
            data-editable=(if editable { "true" } else { "false" }) data-placeholder=(placeholder) {
            div class="editor-fallback" aria-busy="true" {
                @for line in text.lines().filter(|l| !l.trim().is_empty()) { p { (line) } }
                @if text.trim().is_empty() { p class="faint" { (if editable { placeholder } else { "Empty" }) } }
            }
            div class="sync-indicator" data-sync hidden {}
        }
    }
}

pub fn trash_page(frame: Frame<'_>, items: &[TrashItem]) -> Markup {
    let body = html! {
        div class="content content--doc" {
            header class="page-header" {
                div class="page-icon" { (icon("trash-2")) }
                h1 class="page-title page-title--md" { "Trash" }
                div class="page-meta" { "Deleted pages, tables, rows, channels, tickets, files and views you can restore." }
            }
            @if items.is_empty() {
                (empty_state("trash-2", "Trash is empty", "What you delete appears here until you restore it. A channel comes back with its messages.", None))
            } @else {
                ul class="item-list" id="trash-list" {
                    @for i in items {
                        li class="item-row" data-id=(i.id) {
                            span class="item-row__icon" { (icon(facet_icon_name(&i.facet))) }
                            span class="item-row__main" {
                                span class="item-row__title" { (display_title(i.title.as_deref().unwrap_or(""))) }
                                span class="item-row__sub" {
                                    (facet_label(&i.facet))
                                    @if let Some(c) = &i.container_title { " in " (display_title(c)) }
                                    " · deleted"
                                    @if let Some(by) = &i.deleted_by { " by " (by) }
                                    " " (time_ago(i.deleted_at))
                                }
                            }
                            button type="button" class="btn btn--secondary btn--sm" data-action="restore" data-id=(i.id) {
                                (icon("rotate-ccw")) "Restore"
                            }
                        }
                    }
                }
            }
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "trash",
            ..Default::default()
        },
        layout::topbar(layout::crumb_label("trash-2", "Trash"), html! {}),
        body,
    );
    layout::app(frame, "Trash", page)
}

/// The move dialog: a tree of spaces and documents; invalid targets are disabled.
pub fn move_dialog(
    subject: Uuid,
    title: &str,
    current_container: Option<Uuid>,
    places: &[Place],
) -> Markup {
    // Descendants of the subject are invalid targets.
    let mut by_parent: HashMap<Option<Uuid>, Vec<&Place>> = HashMap::new();
    let ids: std::collections::HashSet<Uuid> = places.iter().map(|p| p.id).collect();
    for p in places {
        // Places whose container is not visible are shown at the top level.
        let parent = p.container_id.filter(|c| ids.contains(c));
        by_parent.entry(parent).or_default().push(p);
    }
    fn item(
        p: &Place,
        depth: usize,
        by_parent: &HashMap<Option<Uuid>, Vec<&Place>>,
        subject: Uuid,
        inside_subject: bool,
        current: Option<Uuid>,
    ) -> Markup {
        let inside = inside_subject || p.id == subject;
        let is_current = current == Some(p.id);
        let disabled = inside || !p.writable || is_current;
        let reason = if inside {
            "Cannot move into itself"
        } else if is_current {
            "Current location"
        } else if !p.writable {
            "No permission"
        } else {
            ""
        };
        html! {
            li class="picker-item" style={"--depth:" (depth)} data-title=(p.title.to_lowercase()) {
                button type="submit" class="picker-row" name="container" value=(p.id)
                    disabled[disabled] title=[(!reason.is_empty()).then_some(reason)] {
                    (icon(facet_icon_name(&p.facet)))
                    span class="truncate" { (display_title(&p.title)) }
                    @if !reason.is_empty() { span class="picker-reason" { (reason) } }
                }
                @if let Some(children) = by_parent.get(&Some(p.id)) {
                    ul class="picker-children" {
                        @for c in children { (item(c, depth + 1, by_parent, subject, inside, current)) }
                    }
                }
            }
        }
    }
    html! {
        dialog class="dialog dialog--wide" data-dialog aria-labelledby="move-title" {
            div class="dialog__header" {
                h2 class="dialog__title" id="move-title" { "Move “" (display_title(title)) "”" }
                button type="button" class="icon-btn" data-close aria-label="Close" { (icon("x")) }
            }
            div class="dialog__body" {
                div class="picker-search" {
                    (icon("search"))
                    input class="input input--bare" type="search" placeholder="Find a space or document"
                        data-picker-filter aria-label="Filter" autofocus;
                }
                form class="picker" hx-post={"/ui/nodes/" (subject) "/move"} hx-swap="none" {
                    ul class="picker-list" {
                        @for p in by_parent.get(&None).map(|v| v.as_slice()).unwrap_or(&[]) {
                            (item(p, 0, &by_parent, subject, false, current_container))
                        }
                    }
                    @if places.is_empty() { (empty_state("folder", "Nowhere to move", "There are no spaces you can write to.", None)) }
                }
            }
        }
    }
}
