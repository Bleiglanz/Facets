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
}

pub async fn page(db: Db, user: CurrentUser, hx: Hx, Query(q): Query<Q>) -> AppResult<Response> {
    let q = q.q.chars().take(200).collect::<String>();
    let hits = search::search(&mut *db.conn().await?, &q, 50).await?;
    let f = frame(&db, &user, hx, None, &[]).await?;
    Ok(v::search_page(f, &q, &hits).into_response())
}

pub async fn palette(db: Db, Query(q): Query<Q>) -> AppResult<Markup> {
    let q = q.q.chars().take(200).collect::<String>();
    let mut c = db.conn().await?;
    let hits = if q.trim().is_empty() {
        search::recent(&mut c, 8).await?
    } else {
        search::search(&mut c, &q, 12).await?
    };
    Ok(v::palette_results(&q, &hits))
}
