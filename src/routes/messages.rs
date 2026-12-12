//! Messages under `/ui/`: a page of a container's messages, post, edit, delete, and one
//! message for live patches. Content arrives as editor JSON and leaves as HTML rendered here.

use crate::auth::CurrentUser;
use crate::db::{AppError, AppResult, Db};
use crate::model::messages::{self, Message, Rights};
use crate::model::refs;
use crate::views::messages as v;
use axum::Json;
use axum::extract::{Path, Query};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use maud::Markup;
use serde::Deserialize;
use serde_json::Value;
use sqlx::PgConnection;
use uuid::Uuid;

/// Who is looking, for the messages inside `container`: a reply is moderated by whoever
/// administers the place its thread was started in, and only channel messages have threads.
pub async fn viewer_for(
    conn: &mut PgConnection,
    user: &CurrentUser,
    container: Uuid,
) -> AppResult<v::Viewer> {
    let rights = messages::rights(conn, container).await?;
    let (facet, parent): (String, Option<Uuid>) = sqlx::query_as(
        "select f.name, o.container_id from object o join facet_def f on f.id = o.facet_id
         where o.id = $1",
    )
    .bind(container)
    .fetch_one(&mut *conn)
    .await?;
    let moderate = match (facet.as_str(), parent) {
        ("message", Some(place)) => crate::model::nodes::my_rights(conn, place).await? & 8,
        _ => rights.0 & 8,
    };
    Ok(v::Viewer {
        id: user.id,
        rights: Rights((rights.0 & !8) | moderate),
        threads: facet == "channel",
    })
}

async fn render_one(conn: &mut PgConnection, user: &CurrentUser, m: &Message) -> AppResult<Markup> {
    let viewer = viewer_for(conn, user, m.container_id).await?;
    let refs = refs::resolve(conn, &v::mentioned(std::slice::from_ref(m))).await?;
    Ok(v::message(m, &refs, viewer))
}

#[derive(Deserialize, Default)]
pub struct PageQuery {
    before: Option<Uuid>,
}

/// `GET /ui/messages/{container}?before=`: the newest page, or the page before a message.
pub async fn list(
    db: Db,
    user: CurrentUser,
    Path(container): Path<Uuid>,
    Query(q): Query<PageQuery>,
) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    let viewer = viewer_for(&mut c, &user, container).await?;
    let (msgs, more) = messages::page(&mut c, container, q.before).await?;
    let refs = refs::resolve(&mut c, &v::mentioned(&msgs)).await?;
    Ok(v::items(container, &msgs, more, &refs, viewer))
}

/// The most messages one request for changed messages names.
pub const CHANGED_MAX: usize = 50;

#[derive(Deserialize, Default)]
pub struct ChangedQuery {
    /// Ids of messages, separated by commas.
    #[serde(default)]
    ids: String,
}

/// `GET /ui/messages/{container}/changed?ids=a,b,…`: the named messages of the container
/// as they are now, oldest first, in one answer. A page asks once for everything its
/// events named within a moment; a message that is not in the answer is gone.
pub async fn changed(
    db: Db,
    user: CurrentUser,
    Path(container): Path<Uuid>,
    Query(q): Query<ChangedQuery>,
) -> AppResult<Markup> {
    let mut ids: Vec<Uuid> = Vec::new();
    for part in q.ids.split(',').filter(|p| !p.is_empty()) {
        let id: Uuid = part
            .parse()
            .map_err(|_| AppError::BadRequest("ids: not an id".into()))?;
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    if ids.len() > CHANGED_MAX {
        return Err(AppError::BadRequest("ids: too many".into()));
    }
    let mut c = db.conn().await?;
    let viewer = viewer_for(&mut c, &user, container).await?;
    let msgs = messages::some(&mut c, container, &ids).await?;
    let refs = refs::resolve(&mut c, &v::mentioned(&msgs)).await?;
    Ok(maud::html! { @for m in &msgs { (v::message(m, &refs, viewer)) } })
}

#[derive(Deserialize)]
pub struct Post {
    content: Value,
    /// Files follow: the message may be without text.
    #[serde(default)]
    attachments: bool,
}

/// `POST /ui/messages/{container}`: answers the new message as HTML.
pub async fn post(
    db: Db,
    user: CurrentUser,
    Path(container): Path<Uuid>,
    Json(body): Json<Post>,
) -> AppResult<Response> {
    let mut c = db.conn().await?;
    let id = messages::post(&mut c, container, &body.content, body.attachments).await?;
    let m = messages::one(&mut c, id).await?.ok_or(AppError::NotFound)?;
    Ok((StatusCode::CREATED, render_one(&mut c, &user, &m).await?).into_response())
}

/// `GET /ui/message/{id}`: one message, as it is now (404 once deleted).
pub async fn one(db: Db, user: CurrentUser, Path(id): Path<Uuid>) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    let m = messages::one(&mut c, id).await?.ok_or(AppError::NotFound)?;
    render_one(&mut c, &user, &m).await
}

/// `GET /ui/message/{id}/source`: the content for the composer.
pub async fn source(db: Db, Path(id): Path<Uuid>) -> AppResult<Json<Value>> {
    Ok(Json(messages::source(&mut *db.conn().await?, id).await?))
}

pub async fn edit(
    db: Db,
    user: CurrentUser,
    Path(id): Path<Uuid>,
    Json(body): Json<Post>,
) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    messages::edit(&mut c, id, &body.content).await?;
    let m = messages::one(&mut c, id).await?.ok_or(AppError::NotFound)?;
    render_one(&mut c, &user, &m).await
}

pub async fn delete(db: Db, Path(id): Path<Uuid>) -> AppResult<StatusCode> {
    messages::delete(&mut *db.conn().await?, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// The comments section of an object, with its first page of messages.
pub async fn comments_section(
    conn: &mut PgConnection,
    user: &CurrentUser,
    object: Uuid,
) -> AppResult<Markup> {
    let viewer = viewer_for(conn, user, object).await?;
    let (msgs, more) = messages::page(conn, object, None).await?;
    let refs = refs::resolve(conn, &v::mentioned(&msgs)).await?;
    Ok(v::comments(object, &msgs, more, &refs, viewer))
}

#[derive(Deserialize, Default)]
pub struct MentionQuery {
    #[serde(default)]
    q: String,
}

/// `GET /ui/mention?q=`: what the "@" menu offers.
pub async fn mention(
    db: Db,
    Query(q): Query<MentionQuery>,
) -> AppResult<Json<Vec<refs::Suggestion>>> {
    let query: String = q.q.chars().take(100).collect();
    Ok(Json(refs::suggest(&mut *db.conn().await?, &query).await?))
}

/// `GET /m/{id}`: a message's permanent address leads to the page it is on.
pub async fn permalink(db: Db, Path(id): Path<Uuid>) -> AppResult<Response> {
    let mut c = db.conn().await?;
    let m = messages::one(&mut c, id).await?.ok_or(AppError::NotFound)?;
    // A reply lives on the page of the message it answers.
    let mut place = m.container_id;
    let mut thread = None;
    let (facet, parent): (String, Option<Uuid>) = sqlx::query_as(
        "select f.name, o.container_id from object o join facet_def f on f.id = o.facet_id
         where o.id = $1",
    )
    .bind(place)
    .fetch_one(&mut *c)
    .await?;
    if facet == "message" {
        thread = Some(place);
        place = parent.ok_or(AppError::NotFound)?;
    }
    let target = refs::resolve(&mut c, &[place]).await?;
    let url = target
        .get(&place)
        .and_then(|r| r.url.clone())
        .ok_or(AppError::NotFound)?;
    let in_channel = url.starts_with("/c/");
    let url = match thread {
        Some(t) => format!("{url}?at={t}&thread={t}#m-{id}"),
        None if in_channel => format!("{url}?at={id}#m-{id}"),
        None => format!("{url}#m-{id}"),
    };
    Ok(axum::response::Redirect::to(&url).into_response())
}
