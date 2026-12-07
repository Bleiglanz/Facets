//! Error pages and small page bodies shared by several routes.

use super::icon;
use super::layout::{self, Frame, PageAttrs};
use axum::http::StatusCode;
use maud::{Markup, html};

pub fn error_page(frame: Frame<'_>, status: StatusCode, message: &str) -> Markup {
    let (title, text, ic) = match status.as_u16() {
        404 => (
            "Page not found",
            "This page does not exist, was deleted, or you do not have access to it.",
            "file-search",
        ),
        403 => (
            "No access",
            "You don't have permission to see this page.",
            "lock",
        ),
        _ => ("Something went wrong", message, "triangle-alert"),
    };
    let body = html! {
        div class="error-page" {
            div class="empty__icon" { (icon(ic)) }
            div class="error-page__code" { "ERROR " (status.as_u16()) }
            h1 class="error-page__title" { (title) }
            p class="error-page__text" { (text) }
            div class="page-actions" {
                a class="btn btn--secondary" href="/" { (icon("house")) "Go to Home" }
            }
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "error",
            ..Default::default()
        },
        layout::topbar(html! {}, html! {}),
        body,
    );
    layout::app(frame, title, page)
}
