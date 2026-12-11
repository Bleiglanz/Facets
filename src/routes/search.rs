//! The search page and the quick-open palette.

use super::{Hx, frame};
use crate::auth::CurrentUser;
use crate::db::{AppResult, Db};
use crate::model::{search, tags};
use crate::views::search as v;
use axum::extract::Query;
use axum::response::{IntoResponse, Response};
use maud::Markup;
use serde::Deserialize;

#[derive(Deserialize, Default)]
pub struct Q {
    #[serde(default)]
    q: String,
    /// The type filter: one of `search::TYPES`.
    #[serde(default, rename = "type")]
    kind: String,
    /// Only what carries this tag.
    #[serde(default)]
    tag: Option<String>,
}

pub async fn page(db: Db, user: CurrentUser, hx: Hx, Query(q): Query<Q>) -> AppResult<Response> {
    let kind = search::kind_of(&q.kind);
    let text = q.q.chars().take(200).collect::<String>();
    let (tag, hits) = {
        let mut c = db.conn().await?;
        // A tag that is unknown, deleted or not readable is no filter.
        let tag = match q.tag.as_deref().and_then(|t| t.parse().ok()) {
            Some(id) => tags::get(&mut c, id).await?,
            None => None,
        };
        let hits = search::search(&mut c, &text, kind, 50, tag.as_ref().map(|t| t.id)).await?;
        (tag, hits)
    };
    let f = frame(&db, &user, hx, None, &[]).await?;
    Ok(v::search_page(f, &text, kind, tag.as_ref(), &hits).into_response())
}

pub async fn palette(db: Db, Query(q): Query<Q>) -> AppResult<Markup> {
    let kind = search::kind_of(&q.kind);
    let q = q.q.chars().take(200).collect::<String>();
    let mut c = db.conn().await?;
    // "#name" lists tags.
    if let Some(name) = tags::palette_query(&q) {
        let found = tags::options(&mut c, name, None, 12).await?;
        return Ok(v::palette_tags(name, &found));
    }
    let hits = if q.trim().is_empty() {
        search::recent(&mut c, 8).await?
    } else {
        search::search(&mut c, &q, kind, 12, None).await?
    };
    Ok(v::palette_results(&q, kind, &hits))
}
