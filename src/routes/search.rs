//! The search page and the quick-open palette.

use super::{Hx, frame};
use crate::auth::CurrentUser;
use crate::db::{AppResult, Db};
use crate::model::search;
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
}

pub async fn page(db: Db, user: CurrentUser, hx: Hx, Query(q): Query<Q>) -> AppResult<Response> {
    let kind = search::kind_of(&q.kind);
    let text = q.q.chars().take(200).collect::<String>();
    let hits = search::search(&mut *db.conn().await?, &text, kind, 50).await?;
    let f = frame(&db, &user, hx, None, &[]).await?;
    Ok(v::search_page(f, &text, kind, &hits).into_response())
}

pub async fn palette(db: Db, Query(q): Query<Q>) -> AppResult<Markup> {
    let kind = search::kind_of(&q.kind);
    let q = q.q.chars().take(200).collect::<String>();
    let mut c = db.conn().await?;
    let hits = if q.trim().is_empty() {
        search::recent(&mut c, 8).await?
    } else {
        search::search(&mut c, &q, kind, 12).await?
    };
    Ok(v::palette_results(&q, kind, &hits))
}
