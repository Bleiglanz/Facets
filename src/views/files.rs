//! Files as HTML: an attachment, the attachment list of an object, and the file page.

use super::layout::{self, Frame, PageAttrs, display_title};
use super::node::{node_actions, path_ids};
use super::{absolute_date, icon, icon_class, time_ago};
use crate::model::files::{FileRow, human_size};
use crate::model::nodes::{Crumb, Node};
use crate::model::refs::Ref;
use maud::{Markup, html};
use uuid::Uuid;

/// The icon for a file by what it is.
pub fn file_icon(f: &FileRow) -> &'static str {
    if f.is_image() { "file-image" } else { "file" }
}

/// One attached file: an image as a thumbnail, anything else as a chip with name and
/// size. Both lead to the file page.
pub fn attachment(f: &FileRow) -> Markup {
    html! {
        @if f.is_image() {
            a class="attach attach--image" href={"/f/" (f.id) "/page"} data-file=(f.id) title=(f.name) {
                img src={"/f/" (f.id)} alt=(f.name) loading="lazy" decoding="async";
            }
        } @else {
            a class="attach" href={"/f/" (f.id) "/page"} data-file=(f.id) title=(f.name) {
                span class="attach__icon" { (icon("file")) }
                span class="attach__main" {
                    span class="attach__name" { (f.name) }
                    span class="attach__meta" { (human_size(f.size)) }
                }
            }
        }
    }
}

/// The files of a message, below its text.
pub fn message_files(files: &[FileRow]) -> Markup {
    html! {
        @if !files.is_empty() {
            div class="msg__files" {
                @for f in files { (attachment(f)) }
            }
        }
    }
}

/// The "Attachments" section of a document, a ticket or a row. Writers get the upload
/// button; `web/files.ts` uploads and reloads the section.
pub fn attachments(container: Uuid, files: &[FileRow], can_write: bool) -> Markup {
    html! {
        section class="attachments" id={"attachments-" (container)} data-attachments=(container)
            aria-label="Attachments" hidden[files.is_empty() && !can_write] {
            div class="attachments__head" {
                h2 class="section__title" { (icon("paperclip")) "Attachments" }
                @if can_write {
                    button type="button" class="btn btn--subtle btn--sm" data-upload=(container) {
                        (icon("upload")) span class="btn__label" { "Upload" }
                    }
                    input type="file" multiple hidden data-upload-input aria-label="Choose files to attach";
                }
            }
            @if files.is_empty() {
                p class="attachments__empty" { "No files attached. Upload one, or drop it into the text." }
            } @else {
                div class="attachments__list" {
                    @for f in files { (attachment(f)) }
                }
            }
        }
    }
}

pub fn file_page(
    frame: Frame<'_>,
    node: &Node,
    f: &FileRow,
    crumbs: &[Crumb],
    place: Option<&Ref>,
    below: Markup,
) -> Markup {
    let body = html! {
        div class="content content--doc file-page" {
            header class="page-header" {
                div class="page-icon" { (icon(file_icon(f))) }
                h1 class="page-title page-title--static" { (f.name) }
                div class="page-meta" {
                    span { (if f.is_image() { "Image" } else { "File" }) }
                    span class="dot" {}
                    span { (human_size(f.size)) }
                    span class="dot" {}
                    span title=(absolute_date(f.created_at)) {
                        "Uploaded by " (f.creator.as_deref().unwrap_or("someone")) " " (time_ago(f.created_at))
                    }
                }
                (super::node::tag_line(node))
                div class="page-actions" {
                    a class="btn btn--primary btn--sm" href={"/f/" (f.id) "?download=1"} hx-boost="false" download=(f.name) {
                        (icon("download")) span class="btn__label" { "Download" }
                    }
                    @if let Some(p) = place {
                        @if let Some(url) = &p.url {
                            a class="btn btn--secondary btn--sm" href=(url) {
                                (icon(super::messages::ref_icon(&p.facet)))
                                span class="btn__label truncate" { "Attached to " (display_title(&p.title)) }
                            }
                        }
                    }
                }
            }
            div class="file-preview" {
                @if f.is_image() {
                    a href={"/f/" (f.id)} hx-boost="false" target="_blank" rel="noopener" title="Open the image" {
                        img src={"/f/" (f.id)} alt=(f.name);
                    }
                } @else {
                    div class="file-preview__none" {
                        (icon_class("file", "icon"))
                        p { "No preview for this kind of file." }
                        p class="faint" { (f.media_type) }
                    }
                }
            }
            (below)
        }
    };
    let page = layout::page(
        PageAttrs {
            kind: "file",
            node: Some(node.id),
            path: path_ids(crumbs),
            scopes: [Some(node.id), node.container_id]
                .into_iter()
                .flatten()
                .collect(),
            rights: node.rights,
        },
        layout::topbar(layout::breadcrumb(crumbs), node_actions(node, &[], false)),
        body,
    );
    layout::app(frame, &f.name, page)
}
