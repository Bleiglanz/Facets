//! Tickets as HTML: the Tickets tab of a space with its board and grid, the ticket page
//! and panel, and "My tickets". The properties of a ticket are the catalog-driven row
//! form of `views::table`; nothing here lists ticket fields.

use super::layout::{self, Frame, PageAttrs, display_title};
use super::node::{path_ids, state_widget};
use super::parts::node_menu;
use super::table::row_body;
use super::{avatar, empty_state, icon, icon_class, state_badge, time_ago};
use crate::model::nodes::{Crumb, Transition};
use crate::model::tables::{RowData, Table};
use crate::model::tickets::{Card, Head};
use maud::{Markup, html};
use time::{Date, OffsetDateTime};
use uuid::Uuid;

pub use super::text::ticket_number as number;

/// "Pages | Tickets" on a space page.
/// The tabs of a space page. `active` is "tickets", "tags" or anything else for the pages.
pub fn space_tabs(space: Uuid, active: &str, pages: usize, tickets: i64, tags: usize) -> Markup {
    let on = |tab: &str| (active == tab).then_some("page");
    html! {
        nav class="tabs" aria-label="Sections of this space" {
            a class="tab" href={"/s/" (space)} aria-current=[(!matches!(active, "tickets" | "tags")).then_some("page")] {
                (icon("file-text")) "Pages" span class="tab__count" { (pages) }
            }
            a class="tab" href={"/s/" (space) "?tab=tickets"} aria-current=[on("tickets")] {
                (icon("ticket")) "Tickets" span class="tab__count" data-ticket-count=(space) { (tickets) }
            }
            a class="tab" href={"/s/" (space) "?tab=tags"} aria-current=[on("tags")] {
                (icon("tags")) "Tags" span class="tab__count" { (tags) }
            }
        }
    }
}

/// The Tickets tab: the views as sub-tabs (two built-in ones: the board by state and the
/// grid of all tickets, then the saved ones) and the view itself.
pub fn tickets_tab(shown: &super::viewbar::Shown<'_>) -> Markup {
    let space = shown.source;
    html! {
        section class="tickets" data-tickets=(space) aria-label="Tickets" {
            (super::viewbar::bar(shown, html! {
                @if shown.rights & 4 != 0 {
                    button type="button" class="btn btn--primary btn--sm" data-new-ticket=(space) {
                        (icon("plus")) span class="btn__label" { "New ticket" }
                    }
                }
            }))
            (super::viewbar::host(shown))
        }
    }
}

/// The priority of a ticket: its option's label, in the option's colour.
fn priority_mark(label: &str, color: &str) -> Markup {
    html! {
        span class="chip chip--tag priority" data-color=(super::choice_color(color)) title={"Priority: " (label)} {
            span class="sr-only" { "Priority " } (label)
        }
    }
}

fn due_mark(due: Date, done: bool) -> Markup {
    let today = OffsetDateTime::now_utc().date();
    let late = due < today && !done;
    let text = format!("{} {}", &due.month().to_string()[..3], due.day());
    html! {
        span class={"due" @if late { " due--late" }} title={"Due " (due) @if late { " (overdue)" }} {
            (icon_class("calendar", "icon icon--sm")) (text)
        }
    }
}

/// A ticket as a card: number, title, assignee, priority, due date.
pub fn card(c: &Card, show_state: bool) -> Markup {
    let done = c.category.as_deref() == Some("done");
    html! {
        a class="ticket-card" href={"/k/" (c.id)} data-ticket=(c.id)
            data-state=[c.state.as_deref()] data-to=(c.to.join("|")) {
            span class="ticket-card__top" {
                span class="ticket-card__number" { (number(c.number)) }
                @if show_state {
                    @if let (Some(s), Some(cat)) = (&c.state, &c.category) { (state_badge(s, cat)) }
                }
                @if let Some(sp) = c.space.as_deref().filter(|_| show_state) {
                    span class="ticket-card__space truncate" { (display_title(sp)) }
                }
            }
            span class="ticket-card__title" { (display_title(&c.title)) }
            span class="ticket-card__meta" {
                @if let Some(p) = &c.priority {
                    (priority_mark(p, c.priority_color.as_deref().unwrap_or("gray")))
                }
                @if let Some(d) = c.due { (due_mark(d, done)) }
                span class="ticket-card__spacer" {}
                @if let (Some(id), Some(name)) = (c.assignee_id, &c.assignee) { (avatar(id, name, "sm")) }
            }
        }
    }
}

/// Number, state and the catalog-driven form of a ticket.
fn ticket_body(table: &Table, row: &RowData, head: &Head, transitions: &[Transition]) -> Markup {
    html! {
        div class="ticket" data-ticket-page=(head.id) {
            div class="ticket__head" {
                span class="ticket__number" { (icon("ticket")) (number(head.number)) }
                @if let (Some(s), Some(c)) = (&head.state, &head.category) {
                    (state_widget(head.id, s, c, transitions))
                }
                span class="ticket__by faint" {
                    "Created by " (head.creator.as_deref().unwrap_or("someone")) " " (time_ago(head.created_at))
                    @if head.updated_at > head.created_at {
                        " · edited " @if let Some(by) = &head.editor { "by " (by) " " } (time_ago(head.updated_at))
                    }
                }
            }
            (row_body(table, row, head.rights))
        }
    }
}

fn title_of(table: &Table, row: &RowData) -> String {
    crate::model::tables::row_title(table, row)
}

pub fn ticket_page(
    frame: Frame<'_>,
    table: &Table,
    row: &RowData,
    head: &Head,
    transitions: &[Transition],
    space_crumbs: &[Crumb],
    below: Markup,
) -> Markup {
    let title = title_of(table, row);
    let mut crumbs = space_crumbs.to_vec();
    crumbs.push(Crumb {
        id: head.id,
        facet: "ticket".into(),
        title: format!("{} {}", number(head.number), display_title(&title)),
    });
    let mut path = path_ids(space_crumbs);
    path.push(head.id);
    let body = html! {
        div class="content content--doc" { (ticket_body(table, row, head, transitions)) (below) }
    };
    let right = html! {
        div class="avatar-stack" id="presence" aria-label="People here" {}
        button type="button" class="btn btn--subtle btn--sm" hx-get={"/ui/share/" (head.id)}
            hx-target="#dialog-root" hx-swap="innerHTML" {
            (icon("share-2")) span class="btn__label" { "Share" }
        }
        div class="menu-anchor" {
            button type="button" class="icon-btn" data-menu-trigger aria-haspopup="menu"
                aria-expanded="false" aria-label="More actions" { (icon("ellipsis")) }
            (node_menu(head.id, "ticket", head.rights, false, false))
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "ticket",
            node: Some(head.id),
            path,
            scopes: vec![head.id, head.space],
            rights: head.rights,
        },
        layout::topbar(layout::breadcrumb(&crumbs), right),
        body,
    );
    layout::app(
        frame,
        &format!("{} {}", number(head.number), display_title(&title)),
        page,
    )
}

/// The ticket in the side panel.
pub fn ticket_panel(
    table: &Table,
    row: &RowData,
    head: &Head,
    transitions: &[Transition],
    below: Markup,
) -> Markup {
    html! {
        aside class="panel" role="dialog" aria-label="Ticket" data-panel-row=(head.id) data-panel-table=(table.id) {
            div class="panel__header" {
                button type="button" class="icon-btn" data-close-panel aria-label="Close panel" data-tooltip="Close" {
                    (icon("chevrons-left"))
                }
                a class="btn btn--subtle btn--sm" href={"/k/" (head.id)} data-close-panel-nav {
                    (icon("maximize-2")) "Open as page"
                }
                span class="panel__title" {}
                button type="button" class="btn btn--subtle btn--sm" hx-get={"/ui/share/" (head.id)}
                    hx-target="#dialog-root" hx-swap="innerHTML" { (icon("share-2")) "Share" }
                div class="menu-anchor" {
                    button type="button" class="icon-btn" data-menu-trigger aria-haspopup="menu"
                        aria-expanded="false" aria-label="More actions" { (icon("ellipsis")) }
                    (node_menu(head.id, "ticket", head.rights, false, false))
                }
            }
            div class="panel__body" { (ticket_body(table, row, head, transitions)) (below) }
        }
    }
}

/// "My tickets": what is assigned to the caller, grouped by state category.
pub fn my_tickets_list(cards: &[Card]) -> Markup {
    let groups = [
        ("active", "In progress"),
        ("open", "Open"),
        ("done", "Done"),
    ];
    html! {
        div id="my-tickets" {
            @if cards.is_empty() {
                (empty_state("ticket", "Nothing is assigned to you",
                    "Tickets that are assigned to you appear here, from every space.", None))
            } @else {
                @for (cat, label) in groups {
                    @let mine: Vec<&Card> = cards.iter().filter(|c| c.category.as_deref().unwrap_or("open") == cat).collect();
                    @if !mine.is_empty() {
                        section class="ticket-group" data-category=(cat) {
                            h2 class="section__title" { (label) span class="tab__count" { (mine.len()) } }
                            div class="ticket-list" {
                                @for c in mine { (card(c, true)) }
                            }
                        }
                    }
                }
            }
        }
    }
}

pub fn my_tickets_page(frame: Frame<'_>, me: Uuid, cards: &[Card]) -> Markup {
    let body = html! {
        div class="content content--doc" {
            header class="page-header" {
                div class="page-icon" { (icon("ticket")) }
                h1 class="page-title page-title--static" { "My tickets" }
                div class="page-meta" { span { (super::count_label(cards.len(), "ticket")) " assigned to you" } }
            }
            (my_tickets_list(cards))
        }
    };
    let crumbs = html! {
        nav aria-label="Breadcrumb" class="truncate" {
            ol class="breadcrumb" { li { span aria-current="page" { (icon("ticket")) span { "My tickets" } } } }
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "my-tickets",
            node: None,
            path: vec![],
            // The caller's own notifications (a new assignment), the spaces of the
            // tickets shown (their changes), within the limit of the event stream.
            scopes: {
                let mut v = vec![me];
                for c in cards {
                    if let Some(s) = c.space_id.filter(|s| !v.contains(s)) {
                        v.push(s);
                    }
                }
                v.truncate(90);
                v
            },
            rights: 0,
        },
        layout::topbar(crumbs, html! {}),
        body,
    );
    layout::app(frame, "My tickets", page)
}
