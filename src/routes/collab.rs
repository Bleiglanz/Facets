//! `GET /ws/rt/{object}/{column}`: collaborative editing of one rich-text value.

use crate::auth::CurrentUser;
use crate::collab;
use crate::db::{AppError, AppResult, Db};
use crate::server::AppState;
use axum::extract::ws::WebSocketUpgrade;
use axum::extract::{Path, State};
use axum::http::HeaderMap;
use axum::response::Response;
use uuid::Uuid;

pub async fn ws(
    State(st): State<AppState>,
    db: Db,
    user: CurrentUser,
    headers: HeaderMap,
    Path((object, column)): Path<(Uuid, i32)>,
    upgrade: WebSocketUpgrade,
) -> AppResult<Response> {
    // Browsers send Origin on WebSocket handshakes; it must be our own.
    let origin = headers.get("origin").and_then(|v| v.to_str().ok());
    if origin != Some(st.cfg.public_url.as_str()) {
        return Err(AppError::Forbidden);
    }
    let key = (object, column);
    let rights = {
        let mut conn = db.conn().await?;
        // Not readable, deleted, or not a rich-text column of this object: 404.
        collab::rich_column(&mut conn, key).await?;
        crate::model::nodes::my_rights(&mut conn, object).await?
    };
    if rights & 1 == 0 {
        return Err(AppError::NotFound);
    }
    let can_write = rights & 4 != 0;
    let rooms = st.rooms.clone();
    let shutdown = st.shutdown.clone();
    // The socket belongs to the session: it is closed when the session is over.
    let slot = st
        .live
        .register_socket(crate::auth::session::token_hash(&user.token));
    // Changes are heard from before the upgrade, so that none is missed in between.
    let changes = st.live.subscribe();
    Ok(upgrade
        .max_message_size(collab::MAX_MESSAGE)
        .max_frame_size(collab::MAX_MESSAGE)
        .on_upgrade(move |socket| {
            collab::serve(
                rooms, socket, key, user.id, user.name, can_write, shutdown, slot, changes,
            )
        }))
}
