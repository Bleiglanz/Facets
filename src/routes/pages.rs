//! Full pages: home, space, document, trash.

use super::{Hx, frame};
use crate::auth::CurrentUser;
use crate::db::{AppError, AppResult, Db};
use crate::model::{documents, nodes};
use crate::views::node as v;
use axum::extract::Path;
use axum::response::{IntoResponse, Redirect, Response};
use uuid::Uuid;

pub async fn home(db: Db) -> AppResult<Response> {
    let home = nodes::home_id(&mut *db.conn().await?).await?;
    match home {
        Some(id) => Ok(Redirect::to(&format!("/s/{id}")).into_response()),
        None => Err(AppError::NotFound),
    }
}

pub async fn space(db: Db, user: CurrentUser, hx: Hx, Path(id): Path<Uuid>) -> AppResult<Response> {
    let (node, crumbs, children, transitions) = {
        let mut c = db.conn().await?;
        let node = nodes::get_live(&mut c, id, "space")
            .await?
            .ok_or(AppError::NotFound)?;
        let crumbs = nodes::path(&mut c, id).await?;
        let children = nodes::space_children(&mut c, id).await?;
        let transitions = nodes::transitions(&mut c, id).await?;
        (node, crumbs, children, transitions)
    };
    let f = frame(&db, &user, hx, Some(id), &v::path_ids(&crumbs)).await?;
    Ok(v::space_page(f, &node, &crumbs, &children, &transitions).into_response())
}

pub async fn document(
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Path(id): Path<Uuid>,
) -> AppResult<Response> {
    let (node, crumbs, transitions, column, text) = {
        let mut c = db.conn().await?;
        let node = nodes::get_live(&mut c, id, "document")
            .await?
            .ok_or(AppError::NotFound)?;
        let crumbs = nodes::path(&mut c, id).await?;
        let transitions = nodes::transitions(&mut c, id).await?;
        let column = documents::body_column(&mut c).await?;
        let text = documents::body_text(&mut c, id).await?;
        (node, crumbs, transitions, column, text)
    };
    let f = frame(&db, &user, hx, Some(id), &v::path_ids(&crumbs)).await?;
    Ok(v::document_page(f, &node, &crumbs, &transitions, column, &text).into_response())
}

pub async fn trash(db: Db, user: CurrentUser, hx: Hx) -> AppResult<Response> {
    let items = nodes::trash(&mut *db.conn().await?).await?;
    let f = frame(&db, &user, hx, None, &[]).await?;
    Ok(v::trash_page(f, &items).into_response())
}
