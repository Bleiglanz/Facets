//! Login and account pages.

use super::icon;
use super::layout::{self, Frame, PageAttrs};
use maud::{Markup, html};

pub fn login(username: &str, next: &str, error: Option<&str>) -> Markup {
    layout::auth_page(
        "Sign in",
        html! {
            h1 class="auth__title" { "Sign in" }
            p class="auth__subtitle" { "Welcome back. Sign in to your workspace." }
            @if let Some(e) = error {
                div class="form-error" role="alert" id="login-error" { (icon("circle-alert")) span { (e) } }
            }
            form method="post" action="/login" novalidate {
                input type="hidden" name="next" value=(next);
                div class="field" {
                    label class="label" for="username" { "Username" }
                    input class="input input--lg" id="username" name="username" type="text"
                        value=(username) autocomplete="username" autocapitalize="none" spellcheck="false"
                        required autofocus[username.is_empty()]
                        aria-invalid=[error.map(|_| "true")] aria-describedby=[error.map(|_| "login-error")];
                }
                div class="field" {
                    label class="label" for="password" { "Password" }
                    input class="input input--lg" id="password" name="password" type="password"
                        autocomplete="current-password" required autofocus[!username.is_empty()]
                        aria-invalid=[error.map(|_| "true")];
                }
                div class="form-actions" {
                    button class="btn btn--primary btn--lg btn--block" type="submit" { "Sign in" }
                }
            }
            p class="auth__footer" { "Accounts are created by the workspace administrator." }
        },
    )
}

pub enum Notice<'a> {
    None,
    Error(&'a str),
    Success(&'a str),
}

pub fn account(frame: Frame<'_>, notice: Notice<'_>) -> Markup {
    let user = frame.user;
    let body = html! {
        div class="content content--doc" {
            header class="page-header" {
                div class="page-icon" { (icon("user")) }
                h1 class="page-title page-title--md" { "Account" }
                div class="page-meta" { "Signed in as " strong { (user.name) }
                    @if user.is_master { span class="dot" {} span { "Workspace administrator" } } }
            }
            section class="section" aria-labelledby="pw-title" {
                h2 class="section__title" id="pw-title" { "Change password" }
                div class="card" {
                    @match notice {
                        Notice::Error(e) => div class="form-error" role="alert" { (icon("circle-alert")) span { (e) } },
                        Notice::Success(s) => div class="form-success" role="status" { (icon("check")) span { (s) } },
                        Notice::None => {},
                    }
                    form method="post" action="/account/password" class="stack" hx-target="#page" {
                        div class="field" {
                            label class="label" for="current" { "Current password" }
                            input class="input" id="current" name="current" type="password" autocomplete="current-password" required;
                        }
                        div class="field" {
                            label class="label" for="new" { "New password" }
                            input class="input" id="new" name="new" type="password" autocomplete="new-password" required minlength="10";
                            span class="hint" { "At least 10 characters. Your other sessions will be signed out." }
                        }
                        div class="field" {
                            label class="label" for="confirm" { "Repeat new password" }
                            input class="input" id="confirm" name="confirm" type="password" autocomplete="new-password" required minlength="10";
                        }
                        div class="form-actions" {
                            button class="btn btn--primary" type="submit" { "Change password" }
                        }
                    }
                }
            }
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "account",
            ..Default::default()
        },
        layout::topbar(layout::crumb_label("user", "Account"), html! {}),
        body,
    );
    layout::app(frame, "Account", page)
}
