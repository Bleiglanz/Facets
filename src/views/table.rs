//! The table page and the row page (also shown in the side panel).

use super::layout::{self, Frame, PageAttrs, display_title};
use super::node::{editor_host, node_actions, path_ids, title_field};
use super::parts::node_menu;
use super::{icon, icon_class};
use crate::model::nodes::{Crumb, Node};
use crate::model::tables::{Column, RowData, Table};
use maud::{Markup, html};
use serde_json::Value;
use uuid::Uuid;

pub const INCOMPLETE: &str = "May be incomplete: parts of this table are not visible to you";

pub fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "text" => "type",
        "integer" => "hash",
        "numeric" => "decimals-arrow-right",
        "boolean" => "square-check-big",
        "date" => "calendar",
        "timestamp" => "calendar-clock",
        "richtext" => "align-left",
        "choice" => "circle-chevron-down",
        "relation" => "arrow-left-right",
        "file" => "paperclip",
        "people" => "user",
        _ => "type",
    }
}

pub fn incomplete_chip() -> Markup {
    html! {
        span class="chip chip--warning" data-incomplete title=(INCOMPLETE) {
            (icon("eye-off")) (INCOMPLETE)
        }
    }
}

pub fn table_page(
    frame: Frame<'_>,
    node: &Node,
    table: &Table,
    crumbs: &[Crumb],
    shown: &super::viewbar::Shown<'_>,
    below: Markup,
) -> Markup {
    let incomplete = shown.incomplete;
    let body = html! {
        div class="content content--wide" {
            header class="table-header" {
                (title_field(node, "Untitled"))
                div class="table-header__meta" {
                    span { (icon_class("table-2", "icon icon--sm")) }
                    span { "Table" }
                    span class="dot" {}
                    span data-column-count=(table.id) { (super::count_label(table.columns.len(), "column")) }
                    @if incomplete { (incomplete_chip()) }
                }
                (super::node::tag_line(node))
            }
            (super::viewbar::bar(shown, html! {}))
            (super::viewbar::host(shown))
            (below)
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "table",
            node: Some(node.id),
            path: path_ids(crumbs),
            scopes: vec![node.id],
            rights: node.rights,
        },
        layout::topbar(layout::breadcrumb(crumbs), node_actions(node, &[], false)),
        body,
    );
    layout::app(frame, display_title(&node.title), page)
}

/// The value of a cell as text for an input.
fn cell_text(row: &RowData, c: &Column) -> String {
    match row.cells.get(c.id.to_string()) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Number(n)) => n.to_string(),
        Some(Value::Bool(b)) => b.to_string(),
        _ => String::new(),
    }
}

/// The property list and rich-text fields of a row.
pub fn row_body(table: &Table, row: &RowData, rights: i32) -> Markup {
    let can_write = rights & 4 != 0;
    let primary = table.primary();
    let title = primary.map(|p| cell_text(row, p)).unwrap_or_default();
    html! {
        div class="row-form" data-rowform data-table=(table.id) data-row=(row.id)
            data-editable=(if can_write { "true" } else { "false" }) {
            header class="doc-header" {
                @if let Some(p) = primary {
                    textarea class="page-title" rows="1" data-row-title data-col=(p.id) aria-label=(p.name)
                        placeholder="Untitled" readonly[!can_write] maxlength="2000" { (title) }
                } @else {
                    h1 class="page-title" { "Untitled" }
                }
                (super::tags::line(row.id, &super::tags::from_json(&row.tags), can_write))
            }
            div class="props" {
                @for c in table.columns.iter().filter(|c| !c.primary && c.kind != "richtext") {
                    div class="prop-name" { (icon(kind_icon(if c.people { "people" } else { &c.kind }))) span class="truncate" { (c.name) } }
                    div class="prop-value" { (prop_input(c, row, can_write)) }
                }
            }
            @for c in table.columns.iter().filter(|c| c.kind == "richtext") {
                section class="rich-field" {
                    div class="rich-field__label" { (icon(kind_icon("richtext"))) (c.name) }
                    (editor_host(row.id, c.id, can_write, &cell_text(row, c), "Write something…"))
                }
            }
        }
    }
}

fn prop_input(c: &Column, row: &RowData, can_write: bool) -> Markup {
    let v = cell_text(row, c);
    let id = format!("prop-{}-{}", row.id.simple(), c.id);
    html! {
        @match c.kind.as_str() {
            // A dropdown of coloured chips (web/choice.ts); "empty" is one of the choices.
            "choice" => {
                @let chosen = c.choices.iter().find(|ch| ch.id.to_string() == v);
                div class="choice-picker" data-choice data-col=(c.id)
                    data-choices=(serde_json::to_string(&c.choices).unwrap_or_default()) {
                    button type="button" class="choice-picker__value" id=(id) disabled[!can_write]
                        aria-label=(c.name) aria-haspopup="listbox" data-value=[chosen.map(|ch| ch.id)] {
                        @if let Some(ch) = chosen { (super::choice_chip(&ch.label, &ch.color)) }
                        @else { span class="faint" { "Empty" } }
                    }
                }
            },
            "integer" => input class="input" id=(id) type="text" inputmode="numeric" pattern="-?[0-9][0-9,]*" data-col=(c.id) data-kind="integer" value=(v) data-value=(v) readonly[!can_write] aria-label=(c.name) placeholder="Empty" autocomplete="off";
            "numeric" => input class="input" id=(id) type="text" inputmode="decimal" pattern="-?[0-9][0-9,]*([.][0-9]+)?" data-col=(c.id) data-kind="numeric" value=(v) data-value=(v) readonly[!can_write] aria-label=(c.name) placeholder="Empty" autocomplete="off";
            "boolean" => input class="checkbox" id=(id) type="checkbox" data-col=(c.id) data-kind="boolean" checked[v == "true"] disabled[!can_write] aria-label=(c.name);
            // Typed or picked from the calendar popover (web/datepicker.ts); no native control.
            "date" => input class="input" id=(id) type="text" data-col=(c.id) data-kind="date" data-picker="date" value=(v) readonly[!can_write] aria-label=(c.name) placeholder=(if can_write { "YYYY-MM-DD" } else { "Empty" }) autocomplete="off";
            "timestamp" => input class="input" id=(id) type="text" data-col=(c.id) data-kind="timestamp" data-picker="time" data-value=(v) readonly[!can_write] aria-label=(c.name) placeholder=(if can_write { "YYYY-MM-DD HH:MM" } else { "Empty" }) autocomplete="off";
            // The targets as chips, and the button that opens their picker (web/relation.ts).
            "relation" | "file" => {
                @let empty = Vec::new();
                @let rels = row.relations.get(c.id.to_string()).and_then(Value::as_array).unwrap_or(&empty);
                div class="relation-picker" data-relation data-col=(c.id) data-multi[c.multi]
                    data-target=[c.target.map(|t| t.to_string())] data-target-name=[c.target_name.as_deref()]
                    data-file-col[c.file] data-people[c.people]
                    data-values=(Value::Array(rels.clone()).to_string()) {
                    span class="relation-picker__chips" {
                        @for r in rels { (relation_chip(Some(r), c.target, c.file)) }
                    }
                    button type="button" class="relation-picker__value" id=(id) disabled[!can_write]
                        aria-label=(c.name) aria-haspopup="dialog" {
                        @if rels.is_empty() { span class="faint" { "Empty" } }
                        @else if can_write { (icon(if c.multi { "plus" } else { "pencil" })) }
                    }
                }
            },
            _ => input class="input" id=(id) type="text" data-col=(c.id) data-kind="text" value=(v) readonly[!can_write] aria-label=(c.name) placeholder="Empty";
        }
    }
}

/// One target of a relation or file cell as a chip: a link when it can be opened.
pub fn relation_chip(rel: Option<&Value>, target: Option<Uuid>, file: bool) -> Markup {
    match rel {
        Some(r) if r.get("access").and_then(Value::as_bool) == Some(true) => {
            let title = r.get("title").and_then(Value::as_str).unwrap_or_default();
            let id = r.get("id").and_then(Value::as_str).unwrap_or_default();
            html! {
                @if file {
                    a class="chip chip--link chip--file" href={"/f/" (id) "/page"} data-relation-link {
                        (icon_class("paperclip", "icon icon--sm")) span { (display_title(title)) }
                    }
                } @else if let Some(t) = target {
                    a class="chip chip--link" href={"/t/" (t) "/r/" (id)} data-relation-link { (display_title(title)) }
                } @else {
                    span class="chip" { (display_title(title)) }
                }
            }
        }
        Some(Value::Object(_)) => {
            html! { span class="chip chip--muted" { (icon("lock")) "No access" } }
        }
        _ => html! { span class="faint" { "Empty" } },
    }
}

fn row_crumbs(table_crumbs: &[Crumb], row: Uuid, title: &str) -> Vec<Crumb> {
    let mut v = table_crumbs.to_vec();
    v.push(Crumb {
        id: row,
        facet: "row".into(),
        title: title.to_string(),
    });
    v
}

pub fn row_page(
    frame: Frame<'_>,
    table: &Table,
    row: &RowData,
    rights: i32,
    table_crumbs: &[Crumb],
    state: Option<Markup>,
    below: Markup,
) -> Markup {
    let title = table
        .primary()
        .map(|p| cell_text(row, p))
        .unwrap_or_default();
    let crumbs = row_crumbs(table_crumbs, row.id, &title);
    let mut path = path_ids(table_crumbs);
    path.push(row.id);
    let body = html! { div class="content content--doc" { (row_state(state)) (row_body(table, row, rights)) (below) } };
    let right = html! {
        div class="avatar-stack" id="presence" aria-label="People here" {}
        button type="button" class="btn btn--subtle btn--sm" hx-get={"/ui/share/" (row.id)}
            hx-target="#dialog-root" hx-swap="innerHTML" {
            (icon("share-2")) span class="btn__label" { "Share" }
        }
        div class="menu-anchor" {
            button type="button" class="icon-btn" data-menu-trigger aria-haspopup="menu"
                aria-expanded="false" aria-label="More actions" { (icon("ellipsis")) }
            (node_menu(row.id, "row", rights, false, false))
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "row",
            node: Some(row.id),
            path,
            scopes: vec![row.id, table.id],
            rights,
        },
        layout::topbar(layout::breadcrumb(&crumbs), right),
        body,
    );
    layout::app(frame, display_title(&title), page)
}

/// The row in the side panel (560 px from the right).
pub fn row_panel(
    table: &Table,
    row: &RowData,
    rights: i32,
    state: Option<Markup>,
    below: Markup,
) -> Markup {
    html! {
        aside class="panel" role="dialog" aria-label="Row" data-panel-row=(row.id) data-panel-table=(table.id) {
            div class="panel__header" {
                button type="button" class="icon-btn" data-close-panel aria-label="Close panel" data-tooltip="Close" {
                    (icon("chevrons-left"))
                }
                a class="btn btn--subtle btn--sm" href={"/t/" (table.id) "/r/" (row.id)} data-close-panel-nav {
                    (icon("maximize-2")) "Open as page"
                }
                span class="panel__title" {}
                button type="button" class="btn btn--subtle btn--sm" hx-get={"/ui/share/" (row.id)}
                    hx-target="#dialog-root" hx-swap="innerHTML" { (icon("share-2")) "Share" }
                div class="menu-anchor" {
                    button type="button" class="icon-btn" data-menu-trigger aria-haspopup="menu"
                        aria-expanded="false" aria-label="More actions" { (icon("ellipsis")) }
                    (node_menu(row.id, "row", rights, false, false))
                }
            }
            div class="panel__body" { (row_state(state)) (row_body(table, row, rights)) (below) }
        }
    }
}

/// The workflow state of a row, above its fields.
fn row_state(state: Option<Markup>) -> Markup {
    html! {
        @if let Some(s) = state {
            div class="ticket__head row-state" { (s) }
        }
    }
}
