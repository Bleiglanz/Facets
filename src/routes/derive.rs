//! "Make an X from this": a ticket or a document made from a message, a document, a
//! ticket or a table row. `object_derive` checks the rights on both ends, copies title and
//! text, and links the new object to its source.

use crate::db::{AppError, AppResult, Db};
use crate::model::{nodes, refs};
use crate::views::derive as v;
use axum::Form;
use axum::extract::{Path, Query};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use maud::Markup;
use serde::Deserialize;
use uuid::Uuid;

/// What can be made from an object of the given kind.
fn targets(facet: &str) -> &'static [&'static str] {
    match facet {
        "message" => &["ticket", "document"],
        "document" | "row" => &["ticket"],
        "ticket" => &["document"],
        _ => &[],
    }
}

#[derive(Deserialize)]
pub struct To {
    to: String,
}

/// `GET /ui/derive/{id}?to=ticket|document`: the dialog that asks where to put it.
pub async fn dialog(db: Db, Path(id): Path<Uuid>, Query(q): Query<To>) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    let found = refs::resolve(&mut c, &[id]).await?;
    let src = found.get(&id).ok_or(AppError::NotFound)?;
    if !targets(&src.facet).contains(&q.to.as_str()) {
        return Err(AppError::Rule("this cannot be made from that".into()));
    }
    let mut places = nodes::places(&mut c).await?;
    if q.to == "ticket" {
        // Tickets live in spaces.
        places.retain(|p| p.facet == "space");
    }
    Ok(v::dialog(id, &src.title, &q.to, &places))
}

#[derive(Deserialize)]
pub struct Make {
    to: String,
    container: Uuid,
}

/// `POST /ui/derive/{id}`: makes it and sends the browser there.
pub async fn make(db: Db, Path(id): Path<Uuid>, Form(f): Form<Make>) -> AppResult<Response> {
    if !matches!(f.to.as_str(), "ticket" | "document") {
        return Err(AppError::BadRequest("unknown kind".into()));
    }
    let mut c = db.conn().await?;
    // What cannot be seen is not found, the source like the place for the result.
    crate::model::nodes::must_read(&mut c, id).await?;
    crate::model::nodes::must_read(&mut c, f.container).await?;
    let made: Uuid = sqlx::query_scalar(
        "select object_derive($1, (select id from facet_def where name = $2), $3)",
    )
    .bind(id)
    .bind(&f.to)
    .bind(f.container)
    .fetch_one(&mut *c)
    .await?;
    let url = refs::url_of(&f.to, made).unwrap_or_else(|| "/".into());
    let mut h = HeaderMap::new();
    h.insert(
        "hx-redirect",
        HeaderValue::from_str(&url).map_err(|e| AppError::Internal(e.into()))?,
    );
    Ok((
        StatusCode::CREATED,
        h,
        axum::Json(serde_json::json!({ "id": made, "url": url })),
    )
        .into_response())
}
