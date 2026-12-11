//! HTTP routes: pages, fragments (htmx), JSON API, events (SSE) and collaboration (WebSocket).

pub mod admin;
pub mod api;
pub mod auth;
pub mod channels;
pub mod collab;
pub mod derive;
pub mod events;
pub mod files;
pub mod fragments;
pub mod inbox;
pub mod messages;
pub mod pages;
pub mod refs;
pub mod search;
pub mod sharing;
pub mod tags;
pub mod templates;
pub mod tickets;
pub mod views;
pub mod workflows;

use crate::auth::CurrentUser;
use crate::db::{AppResult, Db};
use crate::model::nodes;
use crate::views::layout::Frame;
use crate::views::parts;
use axum::extract::FromRequestParts;
use axum::http::request::Parts;
use std::collections::HashMap;
use std::convert::Infallible;
use uuid::Uuid;

/// What htmx tells about a request.
#[derive(Clone, Copy, Debug, Default)]
pub struct Hx {
    pub request: bool,
    pub boosted: bool,
    pub history_restore: bool,
}

impl Hx {
    /// An htmx navigation that swaps only `#page`.
    pub fn partial(&self) -> bool {
        self.boosted && !self.history_restore
    }
}

impl<S: Send + Sync> FromRequestParts<S> for Hx {
    type Rejection = Infallible;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, Infallible> {
        let h = &parts.headers;
        let flag = |k: &str| h.get(k).is_some_and(|v| v == "true");
        Ok(Hx {
            request: flag("hx-request"),
            boosted: flag("hx-boosted"),
            history_restore: flag("hx-history-restore-request"),
        })
    }
}

/// Builds the application frame. Full page loads render the sidebar tree with the current
/// node's ancestors expanded; htmx navigations keep the sidebar they have.
pub async fn frame<'a>(
    db: &Db,
    user: &'a CurrentUser,
    hx: Hx,
    current: Option<Uuid>,
    path: &[Uuid],
) -> AppResult<Frame<'a>> {
    if hx.partial() {
        return Ok(Frame {
            user,
            tree: None,
            current,
            partial: true,
        });
    }
    let mut conn = db.conn().await?;
    let roots = nodes::roots(&mut conn).await?;
    let orphans = nodes::orphans(&mut conn).await?;
    let mut expanded = HashMap::new();
    // Expand the ancestors of the current node (not the node itself).
    for id in path.iter().take(path.len().saturating_sub(1)) {
        expanded.insert(*id, nodes::children(&mut conn, *id).await?);
    }
    Ok(Frame {
        user,
        tree: Some(parts::tree(
            &roots,
            &orphans,
            &expanded,
            current,
            user.is_master,
        )),
        current,
        partial: false,
    })
}
