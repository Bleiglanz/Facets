//! Channels: the channel page, threads, read markers, unread counts, direct messages.

use super::messages::viewer_for;
use super::{Hx, frame};
use crate::auth::CurrentUser;
use crate::db::{AppError, AppResult, Db};
use crate::model::{channels, messages, nodes, refs};
use crate::views::channel as v;
use crate::views::node::path_ids;
use axum::extract::{Path, Query};
use axum::http::{HeaderMap, HeaderValue, StatusCode};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use maud::Markup;
use serde::Deserialize;
use serde_json::json;
use std::collections::HashMap;
use uuid::Uuid;

#[derive(Deserialize, Default)]
pub struct ChannelQuery {
    /// A thread to open in the side panel.
    thread: Option<Uuid>,
    /// A message the list must reach back to.
    at: Option<Uuid>,
}

/// `GET /c/{id}`
pub async fn page(
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Path(id): Path<Uuid>,
    Query(q): Query<ChannelQuery>,
) -> AppResult<Response> {
    let mut c = db.conn().await?;
    let node = nodes::get_live(&mut c, id, "channel")
        .await?
        .ok_or(AppError::NotFound)?;
    let channel = channels::get(&mut c, id).await?.ok_or(AppError::NotFound)?;
    let direct = if channel.is_direct {
        // A direct channel is only ever shown to its two participants.
        Some(
            channels::direct(&mut c, id)
                .await?
                .ok_or(AppError::NotFound)?,
        )
    } else {
        None
    };
    let crumbs = if direct.is_some() {
        Vec::new()
    } else {
        nodes::path(&mut c, id).await?
    };
    let members = if direct.is_some() {
        2
    } else {
        channels::members(&mut c, id).await?
    };
    let last_read = channels::last_read(&mut c, id).await?;
    let viewer = viewer_for(&mut c, &user, id).await?;
    let (msgs, more) = match q.at {
        Some(at) => messages::page_at(&mut c, id, at).await?,
        None => messages::page(&mut c, id, None).await?,
    };
    let refs = refs::resolve(&mut c, &messages::mentioned(&msgs)).await?;
    drop(c);
    let f = frame(&db, &user, hx, Some(id), &path_ids(&crumbs)).await?;
    let view = v::ChannelView {
        node: &node,
        channel: &channel,
        crumbs: &crumbs,
        members,
        direct: direct.as_ref(),
        last_read,
        thread: q.thread,
    };
    Ok(v::channel_page(f, view, &msgs, more, &refs, viewer).into_response())
}

/// `GET /ui/thread/{message}`: the thread of a channel message, for the side panel.
pub async fn thread(db: Db, user: CurrentUser, Path(id): Path<Uuid>) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    let root = messages::one(&mut c, id).await?.ok_or(AppError::NotFound)?;
    // Only messages of a channel have threads.
    if channels::get(&mut c, root.container_id).await?.is_none() {
        return Err(AppError::NotFound);
    }
    let viewer = viewer_for(&mut c, &user, id).await?;
    let (replies, more) = messages::page(&mut c, id, None).await?;
    let mut all = replies.clone();
    all.push(root.clone());
    let refs = refs::resolve(&mut c, &messages::mentioned(&all)).await?;
    Ok(v::thread_panel(
        &root,
        root.container_id,
        &replies,
        more,
        &refs,
        viewer,
    ))
}

/// `POST /ui/read/{container}`: the caller has read everything in it.
pub async fn read(db: Db, user: CurrentUser, Path(id): Path<Uuid>) -> AppResult<StatusCode> {
    channels::mark_read(&mut *db.conn().await?, user.id, id).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// `GET /ui/unread`: unread counts for the sidebar. `watch` lists the channels to listen
/// to; `parents` gives, for each unread channel, the places it is inside (outermost first),
/// so that a collapsed space can show that something inside is unread.
pub async fn unread(db: Db) -> AppResult<Json<serde_json::Value>> {
    let mut c = db.conn().await?;
    let unread = channels::unread(&mut c).await?;
    let watch: Vec<String> = channels::readable(&mut c, 60)
        .await?
        .into_iter()
        .map(|id| id.to_string())
        .collect();
    let mut counts = HashMap::new();
    let mut parents = HashMap::new();
    for (id, n) in unread.into_iter().take(60) {
        let path: Vec<String> = nodes::path(&mut c, id)
            .await?
            .into_iter()
            .filter(|p| p.id != id)
            .map(|p| p.id.to_string())
            .collect();
        counts.insert(id.to_string(), n);
        parents.insert(id.to_string(), path);
    }
    let inbox = crate::model::inbox::unread(&mut c).await?;
    Ok(Json(
        json!({ "channels": counts, "watch": watch, "parents": parents, "inbox": inbox }),
    ))
}

#[derive(Deserialize, Default)]
pub struct DirectQuery {
    current: Option<Uuid>,
}

/// `GET /ui/dm`: the "Direct messages" section of the sidebar.
pub async fn directs(db: Db, Query(q): Query<DirectQuery>) -> AppResult<Markup> {
    let list = channels::directs(&mut *db.conn().await?).await?;
    Ok(v::directs(&list, q.current))
}

/// `GET /ui/dm/new`: the dialog that picks a person.
pub async fn direct_dialog(db: Db) -> AppResult<Markup> {
    let people = channels::people(&mut *db.conn().await?).await?;
    Ok(v::direct_dialog(&people))
}

/// `POST /ui/dm/{principal}`: opens the conversation and sends the browser to it.
pub async fn open_direct(db: Db, Path(other): Path<Uuid>) -> AppResult<Response> {
    let id = channels::open_direct(&mut *db.conn().await?, other).await?;
    let url = format!("/c/{id}");
    let mut h = HeaderMap::new();
    h.insert(
        "hx-redirect",
        HeaderValue::from_str(&url).map_err(|e| AppError::Internal(e.into()))?,
    );
    Ok((StatusCode::OK, h, Json(json!({ "id": id, "url": url }))).into_response())
}

#[derive(Deserialize)]
pub struct TopicForm {
    topic: String,
}

/// `POST /ui/channels/{id}/topic`
pub async fn topic(
    db: Db,
    Path(id): Path<Uuid>,
    Form(f): Form<TopicForm>,
) -> AppResult<StatusCode> {
    channels::set_topic(&mut *db.conn().await?, id, &f.topic).await?;
    Ok(StatusCode::NO_CONTENT)
}
