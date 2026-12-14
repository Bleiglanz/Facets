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

/// `GET /inbox/{id}`: opens what a notification is about. It changes nothing: a link
/// from another site can lead here, and a GET must not have an effect. The page marks the
/// notification read with the request below when its link is clicked.
pub async fn open(db: Db, Path(id): Path<i64>) -> AppResult<Response> {
    let url = inbox::target(&mut *db.conn().await?, id)
        .await?
        .ok_or(AppError::NotFound)?;
    Ok(Redirect::to(&url).into_response())
}

/// `POST /ui/inbox/{id}/read`: marks one of the caller's notifications read.
pub async fn read(db: Db, Path(id): Path<i64>) -> AppResult<axum::http::StatusCode> {
    let mut c = db.conn().await?;
    if !inbox::mark(&mut c, Some(id)).await? {
        return Err(AppError::NotFound);
    }
    Ok(axum::http::StatusCode::NO_CONTENT)
}

/// `POST /ui/inbox/read-all`
pub async fn read_all(db: Db) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    inbox::mark(&mut c, None).await?;
    Ok(v::list(&inbox::list(&mut c, SHOWN).await?))
}
