//! Workflows: the list with where each is used, the defaults, the editor's host and the
//! overrides of a space.

use super::admin::{notice, shell};
use super::layout::{Frame, display_title};
use super::{count_label, empty_state, icon, state_badge};
use crate::model::workflows::{Kind, Override, Workflow};
use maud::{Markup, html};
use uuid::Uuid;

const APPLIES: &str = "A change applies to objects created from then on. Existing objects keep the workflow they were created with.";

fn options(flows: &[Workflow], selected: Option<i32>, none: &str) -> Markup {
    html! {
        option value="" selected[selected.is_none()] { (none) }
        @for w in flows {
            option value=(w.id) selected[selected == Some(w.id)] { (w.name) }
        }
    }
}

pub fn list_page(
    frame: Frame<'_>,
    flows: &[Workflow],
    kinds: &[Kind],
    note: Option<(&str, bool)>,
) -> Markup {
    let content = html! {
        section class="section" id="admin-workflows" {
            (notice(note))
            div class="admin-toolbar" {
                span class="admin-toolbar__count" { (count_label(flows.len(), "workflow")) }
                a class="btn btn--primary btn--sm" href="/admin/workflows/new" { (icon("plus")) "New workflow" }
            }
            @if flows.is_empty() {
                (empty_state("workflow", "No workflows yet",
                    "A workflow gives documents, tickets or table rows a state and the moves between states.", None))
            } @else {
                table class="data-table" {
                    thead { tr { th { "Name" } th { "States" } th class="col-optional" { "Used for new" } } }
                    tbody {
                        @for w in flows {
                            tr data-workflow=(w.id) {
                                td { a class="link-strong" href={"/admin/workflows/" (w.id)} { (w.name) } }
                                td {
                                    div class="member-list" {
                                        @for s in &w.states { (state_badge(&s.name, &s.category)) }
                                    }
                                }
                                td class="col-optional" data-used {
                                    @if w.used_by.is_empty() { span class="faint" { "Not used" } }
                                    @else { div class="member-list" { @for u in &w.used_by { span class="chip" { (u) } } } }
                                }
                            }
                        }
                    }
                }
            }
        }
        section class="section" id="admin-defaults" {
            h2 class="section__title" { "Default workflows" }
            p class="hint" { (APPLIES) " A space can override the default in its “Workflows in this space” menu." }
            table class="data-table" {
                thead { tr { th { "New objects of this kind" } th { "Start with the workflow" } } }
                tbody {
                    @for k in kinds {
                        tr {
                            td {
                                span class="cell-user" {
                                    (icon(match k.facet_name.as_str() { "document" => "file-text", "ticket" => "ticket", _ => "table-2" }))
                                    span { (k.label) }
                                    @if k.table.is_some() { span class="faint" { "table" } }
                                }
                            }
                            td {
                                form hx-post="/ui/admin/workflows/default" hx-trigger="change" hx-target="#admin"
                                    hx-select="#admin" hx-swap="outerHTML" {
                                    input type="hidden" name="facet" value=(k.facet);
                                    select class="select select--sm" name="workflow" data-default-for=(k.label)
                                        aria-label={"Default workflow for " (k.label)} {
                                        (options(flows, k.workflow, "No workflow"))
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    };
    shell(frame, "workflows", "Workflows", content)
}

/// The editor is an island: it draws itself from the definition given here.
pub fn editor_page(frame: Frame<'_>, flow: Option<&Workflow>, saved: bool) -> Markup {
    let def = flow
        .map(|w| serde_json::to_string(w).unwrap_or_default())
        .unwrap_or_default();
    let content = html! {
        section class="section" id="admin-workflow" {
            a class="back-link" href="/admin/workflows" { (icon("chevron-left")) "All workflows" }
            h2 class="wf__heading" {
                @match flow { Some(w) => { "Edit “" (w.name) "”" }, None => "New workflow" }
            }
            @if let Some(w) = flow {
                @if !w.used_by.is_empty() {
                    p class="hint" { "Used for new: " (w.used_by.join(", ")) "." }
                }
            }
            @if saved { (notice(Some(("Saved.", false)))) }
            div class="wf-editor" data-workflow-editor data-definition=(def) {
                div class="wf-editor__loading" aria-busy="true" { (super::skeleton_rows(4)) }
            }
        }
    };
    shell(
        frame,
        "workflows",
        flow.map(|w| w.name.as_str()).unwrap_or("New workflow"),
        content,
    )
}

/// "Workflows in this space": one select per kind.
pub fn space_dialog(
    space: Uuid,
    title: &str,
    overrides: &[Override],
    flows: &[Workflow],
    saved: bool,
) -> Markup {
    let name_of = |id: Option<i32>| {
        id.and_then(|i| flows.iter().find(|w| w.id == i))
            .map(|w| w.name.clone())
            .unwrap_or_else(|| "no workflow".into())
    };
    html! {
        dialog class="dialog dialog--wide" data-dialog data-space-workflows=(space) aria-labelledby="sw-title" {
            div class="dialog__header" {
                h2 class="dialog__title" id="sw-title" { "Workflows in “" (display_title(title)) "”" }
                button type="button" class="icon-btn" data-close aria-label="Close" { (icon("x")) }
            }
            div class="dialog__body" id="space-workflows" {
                p class="dialog__hint faint" {
                    "What new objects in this space, and in the spaces inside it, start with. " (APPLIES)
                }
                @if saved { (notice(Some(("Saved. It applies to objects created from now on.", false)))) }
                @if flows.is_empty() {
                    (empty_state("workflow", "No workflows yet", "The workspace administrator creates workflows.", None))
                } @else {
                    div class="sw-list" {
                        @for o in overrides {
                            form class="sw-row" hx-post={"/ui/space-workflows/" (space)} hx-trigger="change"
                                hx-target="#space-workflows" hx-select="#space-workflows" hx-swap="outerHTML" {
                                input type="hidden" name="facet" value=(o.kind.facet);
                                label class="sw-row__label" for={"sw-" (o.kind.facet)} {
                                    (icon(match o.kind.facet_name.as_str() { "document" => "file-text", "ticket" => "ticket", _ => "table-2" }))
                                    span class="truncate" { (o.kind.label) }
                                }
                                select class="select select--sm" name="workflow" id={"sw-" (o.kind.facet)} data-override-for=(o.kind.label) {
                                    (options(flows, o.own, &format!("Inherit ({})", name_of(o.inherited))))
                                }
                            }
                        }
                    }
                }
            }
            div class="dialog__footer" {
                button type="button" class="btn btn--primary" data-close { "Done" }
            }
        }
    }
}
