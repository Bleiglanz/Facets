//! The inbox page and its actions.

use super::{Hx, frame};
use crate::auth::CurrentUser;
use crate::db::{AppError, AppResult, Db};
use crate::model::inbox;
use crate::views::inbox as v;
use axum::extract::Path;
use axum::response::{IntoResponse, Redirect, Response};
use maud::Markup;

const SHOWN: i64 = 100;

/// `GET /inbox`
pub async fn page(db: Db, user: CurrentUser, hx: Hx) -> AppResult<Response> {
    let items = inbox::list(&mut *db.conn().await?, SHOWN).await?;
    let f = frame(&db, &user, hx, None, &[]).await?;
    Ok(v::page(f, user.id, &items).into_response())
}

/// `GET /ui/inbox`: the list alone, for live updates.
pub async fn list(db: Db) -> AppResult<Markup> {
    Ok(v::list(&inbox::list(&mut *db.conn().await?, SHOWN).await?))
}

/// `GET /inbox/{id}`: opens what a notification is about and marks it read. Reading is
/// the only effect, and only on the caller's own row.
pub async fn open(db: Db, Path(id): Path<i64>) -> AppResult<Response> {
    let url = inbox::open(&mut *db.conn().await?, id)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(Redirect::to(&url).into_response())
}

/// `POST /ui/inbox/read-all`
pub async fn read_all(db: Db) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    inbox::mark(&mut c, None).await?;
    Ok(v::list(&inbox::list(&mut c, SHOWN).await?))
}
