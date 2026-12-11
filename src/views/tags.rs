//! Tags: the tag line of an object, the tag page, the Tags tab of a space and the dialog
//! that renames and recolours a tag.

use super::layout::{self, Frame, PageAttrs, display_title};
use super::table::incomplete_chip;
use super::{choice_color, count_label, empty_state, icon, icon_class, time_ago};
use crate::model::nodes::Crumb;
use crate::model::tags::{COLORS, Counted, Tag, TagPage, Tagged};
use maud::{Markup, html};
use uuid::Uuid;

/// A tag as a chip that leads to its page.
pub fn chip(t: &Tag) -> Markup {
    html! {
        a class="chip chip--tag chip--link tag-chip" data-color=(choice_color(&t.color))
            href={"/g/" (t.id)} data-tag=(t.id) title={"Tag: " (t.name)} { (t.name) }
    }
}

/// The tags of rows and tickets come with the row, as JSON.
pub fn from_json(v: &serde_json::Value) -> Vec<Tag> {
    serde_json::from_value(v.clone()).unwrap_or_default()
}

/// The tag line of an object: its tags as chips, and for whoever may change them a button
/// that opens the picker (`web/tags.ts`). The picker answers with this line again.
pub fn line(obj: Uuid, tags: &[Tag], editable: bool) -> Markup {
    html! {
        div class="tag-line" data-tags-of=(obj) data-editable=[editable.then_some("true")]
            role="group" aria-label="Tags" {
            @for t in tags { (chip(t)) }
            @if editable {
                button type="button" class="tag-line__add" data-tag-edit
                    aria-haspopup="dialog" aria-label=(if tags.is_empty() { "Add tags" } else { "Change tags" }) {
                    (icon_class("tag", "icon icon--sm"))
                    @if tags.is_empty() { span { "Add tag" } }
                }
            }
        }
    }
}

/// The tags below a message: only when it has some.
pub fn message_line(obj: Uuid, tags: &[Tag]) -> Markup {
    html! {
        div class="tag-line tag-line--message" data-tags-of=(obj) hidden[tags.is_empty()]
            role="group" aria-label="Tags" {
            @for t in tags { (chip(t)) }
        }
    }
}

fn kind_icon(kind: &str) -> &'static str {
    match kind {
        "row" => "list",
        other => super::facet_icon_name(other),
    }
}

/// Where a tagged object is opened.
fn url(item: &Tagged) -> String {
    match (item.kind.as_str(), item.container_id) {
        ("row", Some(table)) => format!("/t/{table}/r/{}", item.id),
        (kind, _) => crate::model::refs::url_of(kind, item.id).unwrap_or_else(|| "/".into()),
    }
}

pub fn tag_page(
    frame: Frame<'_>,
    tag: &TagPage,
    crumbs: &[Crumb],
    groups: &[(&'static str, Vec<Tagged>)],
    full: bool,
) -> Markup {
    let total: usize = groups.iter().map(|(_, g)| g.len()).sum();
    let can_write = tag.rights & 4 != 0;
    let body = html! {
        div class="content content--doc tag-page" {
            header class="page-header" {
                div class="page-icon" { (icon("tag")) }
                h1 class="page-title page-title--static" {
                    span class="chip chip--tag tag-page__name" data-color=(choice_color(&tag.color)) { (tag.name) }
                }
                div class="page-meta" {
                    span { "Tag in " a class="link" href={"/s/" (tag.space) "?tab=tags"} { (display_title(&tag.space_title)) } }
                    span class="dot" {}
                    span { (count_label(total, "object")) @if full { " or more" } }
                    @if tag.incomplete { (incomplete_chip()) }
                }
                @if can_write {
                    div class="page-actions" {
                        button type="button" class="btn btn--secondary btn--sm"
                            hx-get={"/ui/tags/" (tag.id) "/edit"} hx-target="#dialog-root" hx-swap="innerHTML" {
                            (icon("pencil")) "Rename or recolour"
                        }
                        button type="button" class="btn btn--secondary btn--sm" data-action="delete" data-id=(tag.id) {
                            (icon("trash-2")) "Delete tag"
                        }
                    }
                }
            }
            @if groups.is_empty() {
                (empty_state("tag", "Nothing carries this tag yet",
                    "Add it to a document, a ticket, a row or a message with the tag button under the title.", None))
            }
            @for (label, items) in groups {
                section class="tag-group" {
                    h2 class="section__title" { (label) span class="tab__count" { (items.len()) } }
                    ul class="item-list" {
                        @for i in items {
                            li {
                                a class="item-row" href=(url(i)) data-id=(i.id) {
                                    span class="item-row__icon" { (icon(kind_icon(&i.kind))) }
                                    span class="item-row__main" {
                                        span class="item-row__title" { (display_title(&i.title)) }
                                        @if !i.place.is_empty() {
                                            span class="item-row__sub" { "in " (display_title(&i.place)) }
                                        }
                                    }
                                    span class="item-row__meta" { span class="hide-narrow" { (time_ago(i.changed_at)) } }
                                }
                            }
                        }
                    }
                }
            }
        }
    };
    // The path ends with the tag itself.
    let path: Vec<Uuid> = crumbs.iter().map(|c| c.id).collect();
    let page = layout::page(
        PageAttrs {
            kind: "tag",
            node: Some(tag.id),
            path,
            scopes: vec![tag.id, tag.space],
            rights: tag.rights,
        },
        layout::topbar(layout::breadcrumb(crumbs), html! {}),
        body,
    );
    layout::app(frame, &format!("#{}", tag.name), page)
}

/// The Tags tab of a space: its tags with how often each is used.
pub fn tags_tab(space: Uuid, tags: &[Counted], can_write: bool) -> Markup {
    html! {
        section class="space-tags" data-space-tags=(space) aria-label="Tags" {
            @if tags.is_empty() {
                (empty_state("tags", "No tags in this space yet",
                    if can_write { "Create one from the tag button under the title of a document, a ticket or a row." }
                    else { "Tags that are created in this space appear here." }, None))
            } @else {
                ul class="item-list" {
                    @for t in tags {
                        li {
                            a class="item-row" href={"/g/" (t.id)} data-id=(t.id) {
                                span class="item-row__icon" { (icon("tag")) }
                                span class="item-row__main" {
                                    span class="chip chip--tag" data-color=(choice_color(&t.color)) { (t.name) }
                                }
                                span class="item-row__meta" { (count_label(t.count.max(0) as usize, "object")) }
                            }
                        }
                    }
                }
            }
        }
    }
}

fn color_name(c: &str) -> &'static str {
    match c {
        "blue" => "Blue",
        "green" => "Green",
        "amber" => "Amber",
        "red" => "Red",
        "purple" => "Purple",
        "pink" => "Pink",
        "teal" => "Teal",
        _ => "Gray",
    }
}

/// The swatches of the tag colours, as a radio group that `web/tags.ts` keeps in step with
/// the hidden field `color`.
pub fn swatches(current: &str) -> Markup {
    let current = choice_color(current);
    html! {
        div class="tag-colors" role="radiogroup" aria-label="Colour" data-tag-colors {
            input type="hidden" name="color" value=(current);
            @for c in COLORS {
                button type="button" class={"swatch" @if c == current { " is-selected" }} data-color=(c)
                    role="radio" aria-checked=(if c == current { "true" } else { "false" })
                    aria-label=(color_name(c)) data-tooltip=(color_name(c))
                    tabindex=(if c == current { "0" } else { "-1" }) {}
            }
        }
    }
}

pub fn edit_dialog(tag: &TagPage) -> Markup {
    html! {
        dialog class="dialog" data-dialog aria-labelledby="tag-edit-title" {
            form class="dialog__form" hx-post={"/ui/tags/" (tag.id)} hx-swap="none" {
                div class="dialog__header" {
                    h2 class="dialog__title" id="tag-edit-title" { "Rename or recolour the tag" }
                    button type="button" class="icon-btn" data-close aria-label="Close" { (icon("x")) }
                }
                div class="dialog__body stack" {
                    div class="field" {
                        label class="label" for="tag-name" { "Name" }
                        input class="input" id="tag-name" name="name" value=(tag.name) required
                            maxlength="50" autocomplete="off" autofocus;
                        span class="hint" { "Unique within " (display_title(&tag.space_title)) ". Everything that carries the tag shows the new name." }
                    }
                    div class="field" {
                        span class="label" { "Colour" }
                        (swatches(&tag.color))
                    }
                }
                div class="dialog__footer" {
                    button type="button" class="btn btn--secondary" data-close { "Cancel" }
                    button type="submit" class="btn btn--primary" { "Save" }
                }
            }
        }
    }
}
