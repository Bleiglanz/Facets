//! Admin pages (users and groups), master only.

use super::layout::{self, Frame, PageAttrs};
use super::{avatar, empty_state, group_avatar, icon, time_ago};
use crate::model::admin::{Group, User};
use maud::{Markup, html};
use uuid::Uuid;

fn tabs(current: &str) -> Markup {
    html! {
        nav class="tabs" aria-label="Administration" {
            a class="tab" href="/admin/users" aria-current=[(current == "users").then_some("page")] { (icon("user")) "Users" }
            a class="tab" href="/admin/groups" aria-current=[(current == "groups").then_some("page")] { (icon("users")) "Groups" }
            a class="tab" href="/admin/workflows" aria-current=[(current == "workflows").then_some("page")] { (icon("workflow")) "Workflows" }
        }
    }
}

pub(super) fn notice(n: Option<(&str, bool)>) -> Markup {
    html! {
        @match n {
            Some((m, true)) => div class="form-error" role="alert" { (icon("circle-alert")) span { (m) } },
            Some((m, false)) => div class="form-success" role="status" { (icon("check")) span { (m) } },
            None => {},
        }
    }
}

pub(super) fn shell(frame: Frame<'_>, current: &str, title: &str, content: Markup) -> Markup {
    let body = html! {
        div class="content content--doc admin" id="admin" {
            header class="page-header" {
                div class="page-icon" { (icon("shield")) }
                h1 class="page-title page-title--md" {
                    @if current == "workflows" { "Workflows" } @else { "Users and groups" }
                }
                div class="page-meta" { "Only the workspace administrator sees this page." }
            }
            (tabs(current))
            (content)
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "admin",
            node: None,
            path: vec![],
            scopes: vec![],
            rights: 0,
        },
        layout::topbar(layout::crumb_label("shield", title), html! {}),
        body,
    );
    layout::app(frame, title, page)
}

pub fn users_page(frame: Frame<'_>, users: &[User], note: Option<(&str, bool)>) -> Markup {
    let active = users.iter().filter(|u| u.active).count();
    let content = html! {
        section class="section" id="admin-users" {
            (notice(note))
            div class="admin-toolbar" {
                span class="admin-toolbar__count" { (active) @if active == 1 { " active user" } @else { " active users" } }
                button type="button" class="btn btn--primary btn--sm" data-open-dialog="new-user" { (icon("user-plus")) "New user" }
            }
            @if users.is_empty() {
                (empty_state("users", "No users yet", "Create the first user so people can sign in.", None))
            } @else {
                table class="data-table" {
                    thead { tr { th { "Name" } th class="col-optional" { "Groups" } th { "Status" } th class="col-optional" { "Last active" } th { span class="sr-only" { "Actions" } } } }
                    tbody {
                        @for u in users {
                            tr class=[(!u.active).then_some("is-muted")] {
                                td { span class="cell-user" { (avatar(u.id, &u.name, "sm")) span { (u.name) } } }
                                td class="col-optional" {
                                    @if u.groups.is_empty() { span class="faint" { "—" } }
                                    @else { div class="member-list" { @for g in &u.groups { span class="chip" { (g) } } } }
                                }
                                td {
                                    @if !u.active { span class="status-dot status-dot--off" { "Deactivated" } }
                                    @else if u.sessions > 0 { span class="status-dot" { "Signed in" } }
                                    @else { span class="status-dot status-dot--off" { "Signed out" } }
                                }
                                td class="col-optional" { @if let Some(t) = u.last_seen { (time_ago(t)) } @else { span class="faint" { "Never" } } }
                                td class="actions" {
                                    @if u.active {
                                        div class="menu-anchor" {
                                            button type="button" class="icon-btn" data-menu-trigger aria-haspopup="menu"
                                                aria-expanded="false" aria-label={"Actions for " (u.name)} { (icon("ellipsis")) }
                                            div class="menu" role="menu" hidden {
                                                button type="button" class="menu-item" role="menuitem"
                                                    data-open-dialog="reset-password" data-user=(u.id) data-name=(u.name) {
                                                    (icon("key-round")) "Reset password"
                                                }
                                                div class="menu-sep" {}
                                                button type="button" class="menu-item menu-item--danger" role="menuitem"
                                                    data-open-dialog="deactivate" data-user=(u.id) data-name=(u.name) {
                                                    (icon("user-x")) "Deactivate"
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
        }
        template id="dialog-new-user" {
            dialog class="dialog" data-dialog aria-labelledby="new-user-title" {
                form hx-post="/ui/admin/users" hx-target="#admin" hx-select="#admin" hx-swap="outerHTML" class="dialog__form" {
                    div class="dialog__header" {
                        h2 class="dialog__title" id="new-user-title" { "New user" }
                        button type="button" class="icon-btn" data-close aria-label="Close" { (icon("x")) }
                    }
                    div class="dialog__body stack" {
                        div class="field" {
                            label class="label" for="nu-name" { "Username" }
                            input class="input" id="nu-name" name="name" required maxlength="64" autocomplete="off" autofocus;
                        }
                        div class="field" {
                            label class="label" for="nu-pw" { "Initial password" }
                            input class="input" id="nu-pw" name="password" type="password" required minlength="10" autocomplete="new-password";
                            span class="hint" { "At least 10 characters. Share it with the person; they can change it on their account page." }
                        }
                    }
                    div class="dialog__footer" {
                        button type="button" class="btn btn--secondary" data-close { "Cancel" }
                        button type="submit" class="btn btn--primary" { "Create user" }
                    }
                }
            }
        }
        template id="dialog-reset-password" {
            dialog class="dialog" data-dialog aria-labelledby="reset-title" {
                form hx-post="/ui/admin/users/password" hx-target="#admin" hx-select="#admin" hx-swap="outerHTML" class="dialog__form" {
                    input type="hidden" name="user" data-fill="user";
                    div class="dialog__header" {
                        h2 class="dialog__title" id="reset-title" { "Reset password for " span data-fill-text="name" {} }
                        button type="button" class="icon-btn" data-close aria-label="Close" { (icon("x")) }
                    }
                    div class="dialog__body" {
                        div class="field" {
                            label class="label" for="rp-pw" { "New password" }
                            input class="input" id="rp-pw" name="password" type="password" required minlength="10" autocomplete="new-password" autofocus;
                            span class="hint" { "Their other sessions stay signed in until they change it themselves." }
                        }
                    }
                    div class="dialog__footer" {
                        button type="button" class="btn btn--secondary" data-close { "Cancel" }
                        button type="submit" class="btn btn--primary" { "Set password" }
                    }
                }
            }
        }
        template id="dialog-deactivate" {
            dialog class="dialog" data-dialog aria-labelledby="deact-title" {
                form hx-post="/ui/admin/users/deactivate" hx-target="#admin" hx-select="#admin" hx-swap="outerHTML" class="dialog__form" {
                    input type="hidden" name="user" data-fill="user";
                    div class="dialog__header" {
                        h2 class="dialog__title" id="deact-title" { "Deactivate " span data-fill-text="name" {} "?" }
                        button type="button" class="icon-btn" data-close aria-label="Close" { (icon("x")) }
                    }
                    div class="dialog__body" {
                        p class="dialog__text" { "They are signed out everywhere and can no longer sign in. Their pages stay where they are." }
                    }
                    div class="dialog__footer" {
                        button type="button" class="btn btn--secondary" data-close { "Cancel" }
                        button type="submit" class="btn btn--danger" { "Deactivate" }
                    }
                }
            }
        }
    };
    shell(frame, "users", "Users", content)
}

pub fn groups_page(
    frame: Frame<'_>,
    groups: &[Group],
    users: &[(Uuid, String)],
    note: Option<(&str, bool)>,
) -> Markup {
    let content = html! {
        section class="section" id="admin-groups" {
            (notice(note))
            div class="admin-toolbar" {
                span class="admin-toolbar__count" { (groups.len()) @if groups.len() == 1 { " group" } @else { " groups" } }
                form class="admin-inline-form" hx-post="/ui/admin/groups" hx-target="#admin" hx-select="#admin" hx-swap="outerHTML" {
                    input class="input input--sm" name="name" placeholder="New group name" aria-label="New group name" required maxlength="64" autocomplete="off";
                    button type="submit" class="btn btn--primary btn--sm" { (icon("plus")) "Create group" }
                }
            }
            div class="item-list" {
                @for g in groups {
                    div class="group-card" {
                        div class="group-card__head" {
                            (group_avatar(g.id, &g.name))
                            div class="item-row__main" {
                                div class="item-row__title" { (if g.automatic { "Everyone" } else { &g.name }) }
                                div class="item-row__sub" {
                                    (g.members.len()) @if g.members.len() == 1 { " member" } @else { " members" }
                                    @if g.automatic { " · every user belongs to this group automatically" }
                                }
                            }
                        }
                        @if !g.automatic {
                            div class="member-list" {
                                @for (mid, name) in g.member_ids.iter().zip(&g.members) {
                                    span class="chip chip--removable" {
                                        (name)
                                        button type="button" class="chip__remove" aria-label={"Remove " (name) " from " (g.name)}
                                            hx-post="/ui/admin/groups/member" hx-target="#admin" hx-select="#admin" hx-swap="outerHTML"
                                            hx-vals={"{\"group\":\"" (g.id) "\",\"member\":\"" (mid) "\",\"add\":\"false\"}"} {
                                            (icon("x"))
                                        }
                                    }
                                }
                                @let others: Vec<&(Uuid, String)> = users.iter().filter(|(u, _)| !g.member_ids.contains(u)).collect();
                                @if !others.is_empty() {
                                    form class="admin-inline-form" hx-post="/ui/admin/groups/member" hx-target="#admin" hx-select="#admin" hx-swap="outerHTML" {
                                        input type="hidden" name="group" value=(g.id);
                                        input type="hidden" name="add" value="true";
                                        select class="select select--sm" name="member" aria-label={"Add a member to " (g.name)} required {
                                            option value="" { "Add member…" }
                                            @for (u, n) in others { option value=(u) { (n) } }
                                        }
                                        button type="submit" class="btn btn--secondary btn--sm" { "Add" }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
    };
    shell(frame, "groups", "Groups", content)
}
