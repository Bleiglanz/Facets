//! The share dialog and the activity panel.

use super::layout::display_title;
use super::{avatar, facet_icon_name, group_avatar, icon, node_url, time_ago};
use crate::model::activity;
use crate::model::sharing::{self, COMMENT, EDIT, Entry, FULL, Info, VIEW};
use maud::{Markup, html};
use uuid::Uuid;

fn level_select(id: Uuid, principal: Uuid, rights: i32, name: &str) -> Markup {
    let level = sharing::level_of(rights);
    html! {
        select class="select select--sm" name="rights" aria-label={"Access for " (name)}
            hx-post={"/ui/share/" (id) "/grant"} hx-trigger="change" hx-target="#share-body" hx-swap="outerHTML"
            hx-vals={"{\"principal\":\"" (principal) "\"}"} {
            @for (v, l) in [(VIEW, "Can view"), (COMMENT, "Can comment"), (EDIT, "Can edit"), (FULL, "Full access")] {
                option value=(v) selected[v == level] { (l) }
            }
            option value="0" { "Remove access" }
        }
    }
}

/// The person looking at the dialog.
pub struct Viewer<'a> {
    pub id: Uuid,
    pub name: &'a str,
    pub is_master: bool,
}

fn you() -> Markup {
    html! { span class="share-entry__you" { "you" } }
}

fn who(e: &Entry, own: bool, viewer: &Viewer<'_>) -> Markup {
    html! {
        @if e.kind == "group" { (group_avatar(e.principal_id, &e.name)) } @else { (avatar(e.principal_id, &e.name, "")) }
        div class="share-entry__main" {
            div class="share-entry__name" {
                (if e.name == "everyone" { "Everyone" } else { &e.name })
                @if e.principal_id == viewer.id { (you()) }
            }
            div class="share-entry__sub" {
                @if e.kind == "group" { "Group" } @else { "User" }
                @if !(e.direct && own) { " · inherited" }
            }
        }
    }
}

/// The dialog body (re-rendered after every change).
#[allow(clippy::too_many_arguments)]
pub fn share_body(
    id: Uuid,
    title: &str,
    rights: i32,
    info: &Info,
    entries: &[Entry],
    candidates: &[(Uuid, String, String)],
    error: Option<&str>,
    viewer: &Viewer<'_>,
) -> Markup {
    let admin = rights & 8 != 0;
    // Whoever sees this list has access, whether or not an entry says so (the creator of
    // a restricted page, the workspace administrator): the list never reads as empty.
    let listed = entries.iter().any(|e| e.principal_id == viewer.id);
    let src_title = info
        .source_title
        .as_deref()
        .map(display_title)
        .unwrap_or("a place you cannot open");
    html! {
        div class="dialog__body" id="share-body" {
            @if let Some(e) = error {
                div class="form-error" role="alert" { (icon("circle-alert")) span { (e) } }
            }
            div class="share-source" {
                div class="share-source__icon" {
                    (icon(if info.is_override && !info.inherits { "lock" } else { "users" }))
                }
                div class="share-source__main" {
                    @if !info.is_override {
                        div class="share-source__title" { "Inherits access" }
                        div class="share-source__text" {
                            "Everyone who can open "
                            @match (&info.source_facet, info.source_title.is_some()) {
                                (Some(f), true) => a href=(node_url(f, info.source)) { (src_title) },
                                _ => span { (src_title) },
                            }
                            " can open this too."
                        }
                    } @else if !info.inherits {
                        div class="share-source__title" { "Restricted" }
                        div class="share-source__text" {
                            "Only the people listed below can open this. Administrators of \
                             the place above keep their access."
                        }
                    } @else {
                        div class="share-source__title" { "Own settings, plus inherited access" }
                        div class="share-source__text" {
                            "People listed below, and everyone who can open "
                            @match &info.parent_source {
                                Some((pid, f, t)) => a href=(node_url(f, *pid)) { (display_title(t)) },
                                None => span { "the place above" },
                            }
                            "."
                        }
                    }
                }
                @if admin && (!info.is_override || info.inherits) {
                    button type="button" class="btn btn--secondary btn--sm"
                        hx-post={"/ui/share/" (id) "/restrict"} hx-target="#share-body" hx-swap="outerHTML" {
                        (icon("lock")) "Restrict access"
                    }
                }
            }
            @if admin && info.is_override && !info.inherits {
                label class="share-options" {
                    input type="checkbox" class="checkbox" name="inherits" value="true"
                        hx-post={"/ui/share/" (id) "/inherit"} hx-trigger="change" hx-target="#share-body" hx-swap="outerHTML";
                    "Also give access to everyone who can open the place above"
                }
            }
            @if admin {
                form class="share-add" hx-post={"/ui/share/" (id) "/grant"} hx-target="#share-body" hx-swap="outerHTML"
                    data-share-add {
                    input type="hidden" name="principal" value="";
                    input class="input" type="search" placeholder="Add a user or group" aria-label="Add a user or group"
                        autocomplete="off" data-share-search aria-controls="share-suggest" aria-expanded="false";
                    select class="select" name="rights" aria-label="Access level" style="width:auto" {
                        option value=(VIEW) { "Can view" }
                        option value=(COMMENT) { "Can comment" }
                        option value=(EDIT) selected { "Can edit" }
                        option value=(FULL) { "Full access" }
                    }
                    button type="submit" class="btn btn--primary" disabled data-share-submit { "Add" }
                    div class="share-suggest" id="share-suggest" role="listbox" hidden {
                        @for (pid, name, kind) in candidates {
                            button type="button" class="menu-item" role="option" data-principal=(pid)
                                data-name=(name.to_lowercase()) data-label=(if name == "everyone" { "Everyone" } else { name }) {
                                @if kind == "group" { (group_avatar(*pid, name)) } @else { (avatar(*pid, name, "sm")) }
                                span { (if name == "everyone" { "Everyone" } else { name }) }
                                span class="menu-item__hint" { (if kind == "group" { "Group" } else { "User" }) }
                            }
                        }
                        div class="menu-label" data-share-none hidden { "Nobody matches" }
                    }
                }
                ul class="share-list" aria-label="People with access" {
                    @if !listed {
                        li class="share-entry" data-share-self {
                            (avatar(viewer.id, viewer.name, ""))
                            div class="share-entry__main" {
                                div class="share-entry__name" { (viewer.name) (you()) }
                                div class="share-entry__sub" {
                                    @if viewer.is_master { "Workspace administrator" } @else { "User" }
                                }
                            }
                            span class="share-entry__level" { (sharing::level_label(rights)) }
                        }
                    }
                    @for e in entries {
                        li class="share-entry" {
                            (who(e, info.is_override, viewer))
                            // Entries are editable only on the object's own settings.
                                    @if e.direct && info.is_override {
                                (level_select(id, e.principal_id, e.rights, &e.name))
                            } @else {
                                span class="share-entry__level" { (sharing::level_label(e.rights)) }
                            }
                        }
                    }
                }
                @if !viewer.is_master {
                    p class="share-note" { (icon("shield")) "The workspace administrator always has access." }
                }
            } @else {
                p class="share-options" {
                    "You " (sharing::level_label(rights).to_lowercase()) " “" (display_title(title)) "”. "
                    "Ask someone with full access to change who can open it."
                }
            }
        }
    }
}

pub fn share_dialog(body: Markup, title: &str) -> Markup {
    html! {
        dialog class="dialog dialog--wide" data-dialog aria-labelledby="share-title" {
            div class="dialog__header" {
                h2 class="dialog__title" id="share-title" { "Share “" (display_title(title)) "”" }
                button type="button" class="icon-btn" data-close aria-label="Close" { (icon("x")) }
            }
            (body)
            div class="dialog__footer" {
                button type="button" class="btn btn--secondary" data-close { "Done" }
            }
        }
    }
}

/// The activity side panel.
pub fn activity_panel(id: Uuid, facet: &str, title: &str, entries: &[activity::Entry]) -> Markup {
    html! {
        aside class="panel" role="dialog" aria-label="Activity" data-panel-activity=(id) {
            div class="panel__header" {
                button type="button" class="icon-btn" data-close-panel aria-label="Close panel" { (icon("chevrons-left")) }
                span class="panel__title" { "Activity" }
            }
            div class="panel__body" {
                p class="activity-subject" {
                    (icon(facet_icon_name(facet))) span { (display_title(title)) }
                }
                @if entries.is_empty() {
                    (super::empty_state("history", "No activity yet", "Changes to this page will appear here.", None))
                } @else {
                    ol class="activity" {
                        @for e in entries {
                            li class="activity__item" {
                                (avatar(e.actor, e.actor_name.as_deref().unwrap_or("?"), "sm"))
                                div class="activity__text" {
                                    span class="activity__who" { (e.actor_name.as_deref().unwrap_or("Someone")) }
                                    " "
                                    span class="activity__what" { (activity::describe(e)) }
                                    @if let Some(d) = detail(e) { span class="activity__detail" { (d) } }
                                    span class="activity__when" { (time_ago(e.ts)) }
                                }
                            }
                        }
                    }
                }
            }
        }
    }
}

/// The new value of a cell change, shortened.
fn detail(e: &activity::Entry) -> Option<String> {
    if e.kind != "set" {
        return None;
    }
    let v = e.new.as_ref()?;
    let s = match v {
        serde_json::Value::Null => "(empty)".to_string(),
        serde_json::Value::String(s) => s.clone(),
        serde_json::Value::Bool(b) => if *b { "checked" } else { "unchecked" }.to_string(),
        other => other.to_string(),
    };
    let short: String = s.chars().take(80).collect();
    Some(if s.chars().count() > 80 {
        format!("{short}…")
    } else {
        short
    })
}
