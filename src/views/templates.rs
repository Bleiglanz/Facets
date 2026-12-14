//! Templates: the gallery ("From template…"), the page of one template, and the dialog of
//! "Save as template".

use super::layout::{self, Frame, PageAttrs, display_title};
use super::{empty_state, facet_icon_name, facet_label, icon, node_url};
use crate::model::templates::{OUTLINE_LIMIT, OutlineItem, Template};
use maud::{Markup, html};
use std::collections::HashMap;
use uuid::Uuid;

pub type Outlines = HashMap<Uuid, Vec<OutlineItem>>;

fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "column" => "columns-3",
        k => facet_icon_name(k),
    }
}

/// The preview of a blueprint's structure: what is inside it, a few lines.
fn outline(items: &[OutlineItem], limit: usize) -> Markup {
    // The first line is the blueprint itself.
    let inside = items.get(1..).unwrap_or(&[]);
    html! {
        @if inside.is_empty() {
            p class="template-outline template-outline--empty faint" { "A single page" }
        } @else {
            ul class="template-outline" aria-label="Structure" {
                @for i in inside.iter().take(limit) {
                    li class="template-outline__item" style={"--depth:" (i.depth - 1)} data-kind=(i.kind) {
                        (icon(kind_icon(&i.kind)))
                        span class="truncate" { (display_title(&i.title)) }
                    }
                }
                @if inside.len() > limit {
                    li class="template-outline__more faint" { "and " (inside.len() - limit) " more" }
                }
            }
        }
    }
}

fn by_line(t: &Template) -> Markup {
    html! {
        span class="template-card__kind" {
            (icon(facet_icon_name(&t.kind))) (facet_label(&t.kind))
        }
        span class="dot" {}
        span class="faint" {
            @match &t.author { Some(a) => { "by " (a) } None => { "Built in" } }
        }
    }
}

fn card(t: &Template, outlines: &Outlines, container: Option<Uuid>) -> Markup {
    let none = Vec::new();
    let items = outlines.get(&t.id).unwrap_or(&none);
    html! {
        li class="template-card" data-template=(t.id) data-kind=(t.kind) {
            div class="template-card__head" {
                a class="template-card__name" href={"/templates/" (t.id)} { (t.name) }
                div class="template-card__meta" { (by_line(t)) }
            }
            @if !t.description.is_empty() {
                p class="template-card__text" { (t.description) }
            }
            (outline(items, OUTLINE_LIMIT))
            @if let Some(c) = container {
                form class="template-card__use" hx-post={"/ui/templates/" (t.id) "/use"} hx-swap="none"
                    hx-disabled-elt="find button" {
                    input type="hidden" name="container" value=(c);
                    button type="submit" class="btn btn--primary btn--sm" { "Use this template" }
                }
            }
        }
    }
}

fn cards(list: &[Template], outlines: &Outlines, container: Option<Uuid>) -> Markup {
    html! {
        @if list.is_empty() {
            (empty_state("layout-template", "No templates yet",
                "Save a document, a table or a space as a template from its “⋯” menu.", None))
        } @else {
            ul class="template-grid" {
                @for t in list { (card(t, outlines, container)) }
            }
        }
    }
}

/// `GET /ui/templates?container=`: the gallery as a dialog; a template is used into the
/// container the "+" belongs to.
pub fn gallery_dialog(
    list: &[Template],
    outlines: &Outlines,
    container: Uuid,
    place: &str,
) -> Markup {
    html! {
        dialog class="dialog dialog--gallery" data-dialog data-template-gallery aria-labelledby="gallery-title" {
            div class="dialog__header" {
                h2 class="dialog__title" id="gallery-title" { "New from a template" }
                button type="button" class="icon-btn" data-close aria-label="Close" { (icon("x")) }
            }
            div class="dialog__body" {
                p class="dialog__hint faint" {
                    "A copy of the template is put in “" (display_title(place)) "”. The template itself stays as it is."
                }
                (cards(list, outlines, Some(container)))
            }
            div class="dialog__footer" {
                a class="btn btn--secondary" href="/templates" { "All templates" }
                button type="button" class="btn btn--secondary" data-close { "Cancel" }
            }
        }
    }
}

/// `GET /templates`
pub fn gallery_page(frame: Frame<'_>, list: &[Template], outlines: &Outlines) -> Markup {
    let body = html! {
        div class="content content--wide templates-page" {
            header class="page-header" {
                div class="page-icon" { (icon("layout-template")) }
                h1 class="page-title page-title--static" { "Templates" }
                div class="page-meta" {
                    span { "Blueprints of documents, tables and spaces. Use one from a “+” menu with “From template…”." }
                }
            }
            (cards(list, outlines, None))
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "templates",
            node: None,
            path: Vec::new(),
            scopes: Vec::new(),
            rights: 0,
        },
        layout::topbar(
            layout::crumb_label("layout-template", "Templates"),
            html! {},
        ),
        body,
    );
    layout::app(frame, "Templates", page)
}

/// `GET /templates/{id}`: name and description (to edit for whoever may write the
/// template), the structure, and the way to the blueprint itself.
pub fn template_page(frame: Frame<'_>, t: &Template, outlines: &Outlines) -> Markup {
    let can_write = t.rights & 4 != 0;
    let none = Vec::new();
    let items = outlines.get(&t.id).unwrap_or(&none);
    let body = html! {
        div class="content content--doc template-page" data-template=(t.id) {
            header class="page-header" {
                div class="page-icon" { (icon("layout-template")) }
                h1 class="page-title page-title--static" data-title-of=(t.id) { (t.name) }
                div class="page-meta" { span { "Template" } span class="dot" {} (by_line(t)) }
                div class="page-actions" {
                    a class="btn btn--secondary btn--sm" href=(node_url(&t.kind, t.source)) data-open-blueprint {
                        (icon(facet_icon_name(&t.kind)))
                        @if can_write { "Open the blueprint to edit it" } @else { "Open the blueprint" }
                    }
                    @if can_write {
                        button type="button" class="btn btn--secondary btn--sm" data-action="delete" data-id=(t.id) {
                            (icon("trash-2")) "Delete template"
                        }
                    }
                }
            }
            @if can_write {
                form class="stack template-form" hx-post={"/ui/templates/" (t.id)} hx-swap="none" {
                    div class="field" {
                        label class="label" for="template-name" { "Name" }
                        input class="input" id="template-name" name="name" value=(t.name) required
                            maxlength="200" autocomplete="off";
                    }
                    div class="field" {
                        label class="label" for="template-description" { "Description" }
                        textarea class="textarea" id="template-description" name="description"
                            rows="3" maxlength="2000" { (t.description) }
                        span class="hint" { "Shown in the gallery, so that others know what the template is for." }
                    }
                    div { button type="submit" class="btn btn--primary btn--sm" { "Save" } }
                }
            } @else if !t.description.is_empty() {
                p class="template-page__text" { (t.description) }
            }
            section class="template-page__structure" {
                h2 class="section__title" { "What a copy contains" }
                (outline(items, 200))
                p class="hint" {
                    "Using the template copies the blueprint. A table comes without rows; a space comes with its pages, tables, channels and views, without tickets and messages."
                }
            }
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "template",
            node: Some(t.id),
            path: Vec::new(),
            scopes: vec![t.id],
            rights: t.rights,
        },
        layout::topbar(
            html! {
                nav aria-label="Breadcrumb" class="truncate" {
                    ol class="breadcrumb" {
                        li { a href="/templates" { span class="truncate" { "Templates" } } }
                        li {
                            span aria-current="page" {
                                (icon("layout-template"))
                                span class="truncate" data-title-of=(t.id) { (t.name) }
                            }
                        }
                    }
                }
            },
            html! {},
        ),
        body,
    );
    layout::app(frame, &t.name, page)
}

/// `GET /ui/templates/save/{id}`
/// What a copy does to access, said where the original had rules of its own.
fn access_warning(text: &str) -> Markup {
    html! {
        p class="dialog__warning" role="note" { (icon("triangle-alert")) span { (text) } }
    }
}

/// The question before a duplicate of something with an access list of its own.
pub fn duplicate_dialog(source: Uuid, title: &str) -> Markup {
    html! {
        dialog class="dialog" data-dialog data-duplicate-confirm aria-labelledby="duplicate-title" {
            form class="dialog__form" hx-post={"/ui/nodes/" (source) "/duplicate?confirm=true"} hx-swap="none"
                hx-disabled-elt="find button[type=submit]" {
                div class="dialog__header" {
                    h2 class="dialog__title" id="duplicate-title" { "Duplicate without its access rules?" }
                    button type="button" class="icon-btn" data-close aria-label="Close" { (icon("x")) }
                }
                div class="dialog__body stack" {
                    (access_warning(&format!(
                        "“{}” or something in it has its own access list. Access lists are not \
                         copied: the copy can be seen and changed by everyone who has access to \
                         the place it is created in.",
                        crate::views::text::display_title(title)
                    )))
                }
                div class="dialog__footer" {
                    button type="button" class="btn btn--secondary" data-close autofocus { "Cancel" }
                    button type="submit" class="btn btn--primary" { "Duplicate" }
                }
            }
        }
    }
}

pub fn save_dialog(source: Uuid, facet: &str, title: &str, restricted: bool) -> Markup {
    let what = match facet {
        "datatable" => "The table’s columns, options and views are copied; its rows are not.",
        "space" => {
            "The space is copied with its pages, tables, channels and views; tickets, messages and rows are not."
        }
        _ => "The page is copied with its text and the pages below it.",
    };
    html! {
        dialog class="dialog" data-dialog data-template-save aria-labelledby="template-save-title" {
            form class="dialog__form" hx-post={"/ui/templates/save/" (source)} hx-swap="none"
                hx-disabled-elt="find button[type=submit]" {
                div class="dialog__header" {
                    h2 class="dialog__title" id="template-save-title" { "Save as template" }
                    button type="button" class="icon-btn" data-close aria-label="Close" { (icon("x")) }
                }
                div class="dialog__body stack" {
                    p class="dialog__hint faint" {
                        (what) " Everyone in the workspace can see and use the template."
                    }
                    @if restricted {
                        (access_warning(
                            "This has its own access list, or something in it has. Access lists \
                             are not copied: everyone in the workspace can read what the template \
                             contains."
                        ))
                    }
                    div class="field" {
                        label class="label" for="template-save-name" { "Name" }
                        input class="input" id="template-save-name" name="name" value=(title) required
                            maxlength="200" autocomplete="off" autofocus;
                    }
                    div class="field" {
                        label class="label" for="template-save-description" { "Description" }
                        textarea class="textarea" id="template-save-description" name="description"
                            rows="3" maxlength="2000" placeholder="What is it for?" {}
                    }
                }
                div class="dialog__footer" {
                    button type="button" class="btn btn--secondary" data-close { "Cancel" }
                    button type="submit" class="btn btn--primary" { "Save template" }
                }
            }
        }
    }
}
