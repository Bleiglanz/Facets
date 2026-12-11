//! The search page and the quick-open palette results.

use super::layout::{self, Frame, PageAttrs, display_title};
use super::{empty_state, facet_icon_name, facet_label, icon, node_url, time_ago};
use crate::model::search::{Hit, MARK_END, MARK_START, TYPES};
use crate::model::tags::{TagOption, TagPage};
use maud::{Markup, html};

/// A snippet with <mark> around matches; the text itself stays escaped.
fn snippet(s: &str) -> Markup {
    let mut parts = Vec::new();
    let mut rest = s;
    while let Some(start) = rest.find(MARK_START) {
        parts.push((false, &rest[..start]));
        let after = &rest[start + MARK_START.len()..];
        match after.find(MARK_END) {
            Some(end) => {
                parts.push((true, &after[..end]));
                rest = &after[end + MARK_END.len()..];
            }
            None => {
                rest = after;
                break;
            }
        }
    }
    parts.push((false, rest));
    html! {
        @for (marked, text) in parts {
            @if marked { mark { (text) } } @else { (text) }
        }
    }
}

fn sub(h: &Hit) -> Markup {
    html! {
        @if h.facet == "message" {
            "Message" @if let Some(who) = &h.container_title { " by " (who) }
        } @else {
            (facet_label(&h.facet))
            @if let Some(c) = &h.container_title { " in " (display_title(c)) }
        }
    }
}

/// What a hit says under its title: the matching words, and for a message who wrote it.
fn detail(h: &Hit) -> Markup {
    html! {
        @match &h.snippet {
            Some(s) => {
                @if h.facet == "message" {
                    @if let Some(who) = &h.container_title { (who) ": " }
                }
                (snippet(s))
            },
            None => (sub(h)),
        }
    }
}

fn search_url(q: &str, kind: &str, tag: Option<&TagPage>) -> String {
    let mut url = format!("/search?q={}", urlencode(q.trim()));
    if !kind.is_empty() {
        url.push_str("&type=");
        url.push_str(kind);
    }
    if let Some(t) = tag {
        url.push_str(&format!("&tag={}", t.id));
    }
    url
}

pub fn search_page(
    frame: Frame<'_>,
    q: &str,
    kind: &str,
    tag: Option<&TagPage>,
    hits: &[Hit],
) -> Markup {
    let body = html! {
        div class="content content--doc" {
            header class="page-header" {
                h1 class="page-title page-title--md" { "Search" }
            }
            form class="search-form" method="get" action="/search" role="search" {
                (icon("search"))
                input class="input input--bare" type="search" name="q" value=(q) autofocus
                    placeholder="Search titles, text, messages and ticket numbers" aria-label="Search";
                @if !kind.is_empty() { input type="hidden" name="type" value=(kind); }
                @if let Some(t) = tag { input type="hidden" name="tag" value=(t.id); }
            }
            nav class="search-types" aria-label="Type" {
                @for (k, label) in TYPES {
                    a class="chip chip--choice" href=(search_url(q, k, tag)) data-type=(k)
                        aria-current=[(k == kind).then_some("true")] { (label) }
                }
            }
            div class="search-tag" data-search-tag data-url=(search_url(q, kind, None)) {
                @match tag {
                    Some(t) => {
                        span class="faint" { "Tagged" }
                        span class="chip chip--tag" data-color=(super::choice_color(&t.color)) { (t.name) }
                        a class="icon-btn icon-btn--xs" href=(search_url(q, kind, None))
                            aria-label="Remove the tag filter" data-tooltip="Remove the tag filter" { (icon("x")) }
                    }
                    None => {
                        button type="button" class="btn btn--subtle btn--sm" data-tag-filter aria-haspopup="dialog" {
                            (icon("tag")) "Filter by tag"
                        }
                    }
                }
            }
            @if q.trim().is_empty() {
                (empty_state("search", "Search your workspace", "Find pages, channels, tickets and files by title, tickets by number, and documents, tickets and messages by any word in their text.", None))
            } @else if hits.is_empty() {
                (empty_state("search-x", "No results", &match tag {
                    Some(t) => format!("Nothing you can open that is tagged “{}” matches “{}”.", t.name, q.trim()),
                    None => format!("Nothing you can open matches “{}”.", q.trim()),
                }, None))
            } @else {
                p class="search-count" role="status" {
                    (hits.len()) @if hits.len() == 1 { " result" } @else { " results" }
                }
                div class="item-list" {
                    @for h in hits {
                        a class="item-row item-row--hover search-hit" href=(node_url(&h.facet, h.id)) data-facet=(h.facet)
                            hx-boost=[(h.facet == "message").then_some("false")] {
                            span class="item-row__icon" { (icon(facet_icon_name(&h.facet))) }
                            span class="item-row__main" {
                                span class="item-row__title" { (display_title(&h.title)) }
                                span class="item-row__sub" { (detail(h)) }
                            }
                            @if let Some(t) = h.changed_at { span class="item-row__meta" { (time_ago(t)) } }
                        }
                    }
                }
            }
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "search",
            node: None,
            path: vec![],
            scopes: vec![],
            rights: 0,
        },
        layout::topbar(layout::crumb_label("search", "Search"), html! {}),
        body,
    );
    layout::app(frame, "Search", page)
}

/// Palette results: a list of options; empty query lists recent changes.
pub fn palette_results(q: &str, kind: &str, hits: &[Hit]) -> Markup {
    html! {
        @if hits.is_empty() {
            div class="palette__section" role="presentation" {
                @if q.trim().is_empty() { "Nothing changed recently" } @else { "No results" }
            }
            @if !q.trim().is_empty() {
                a class="palette__item" role="option" href=(search_url(q, kind, None)) id="palette-opt-0" {
                    (icon("search"))
                    span class="palette__item-main" {
                        span class="palette__item-title" { "Search for “" (q.trim()) "”" }
                    }
                }
            }
        } @else {
            div class="palette__section" role="presentation" {
                @if q.trim().is_empty() { "Recently changed" } @else { "Results" }
            }
            @for (i, h) in hits.iter().enumerate() {
                a class="palette__item" role="option" id={"palette-opt-" (i)} href=(node_url(&h.facet, h.id))
                    data-facet=(h.facet) aria-selected=(if i == 0 { "true" } else { "false" }) {
                    (icon(facet_icon_name(&h.facet)))
                    span class="palette__item-main" {
                        span class="palette__item-title" { (display_title(&h.title)) }
                        span class="palette__item-sub" { (detail(h)) }
                    }
                }
            }
        }
    }
}

/// Palette results for "#name": the tags whose name contains it.
pub fn palette_tags(name: &str, tags: &[TagOption]) -> Markup {
    html! {
        div class="palette__section" role="presentation" {
            @if tags.is_empty() {
                @if name.is_empty() { "No tags yet" } @else { "No tag matches" }
            } @else { "Tags" }
        }
        @for (i, t) in tags.iter().enumerate() {
            a class="palette__item" role="option" id={"palette-opt-" (i)} href={"/g/" (t.id)}
                data-facet="tag" aria-selected=(if i == 0 { "true" } else { "false" }) {
                (icon("tag"))
                span class="palette__item-main" {
                    span class="palette__item-title" {
                        span class="chip chip--tag" data-color=(super::choice_color(&t.color)) { (t.name) }
                    }
                    span class="palette__item-sub" { "Tag in " (display_title(&t.space_title)) }
                }
            }
        }
    }
}

fn urlencode(s: &str) -> String {
    let mut out = String::new();
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn snippets_mark_matches_and_escape_text() {
        let s = format!("a <b> {MARK_START}plan{MARK_END} c");
        let html = snippet(&s).into_string();
        assert_eq!(html, "a &lt;b&gt; <mark>plan</mark> c");
    }
}
