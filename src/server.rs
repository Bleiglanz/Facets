//! Application state, router and the serve loop.

use crate::auth::CurrentUser;
use crate::auth::middleware::{csrf, request_id, require_session, security_headers};
use crate::auth::ratelimit::LoginLimiter;
use crate::config::Config;
use crate::db::{AppError, ErrorMarker};
use crate::routes::{self, Hx};
use crate::shutdown::Shutdown;
use crate::views;
use anyhow::Result;
use axum::Router;
use axum::extract::{FromRequestParts, Request, State};
use axum::http::Method;
use axum::middleware::{Next, from_fn_with_state};
use axum::response::{IntoResponse, Response};
use axum::routing::{get, patch, post};
use sqlx::PgPool;
use std::sync::Arc;
use std::time::Duration;
use tokio::net::TcpListener;

/// How often expired sessions are deleted and their connections closed.
const SESSION_SWEEP: Duration = Duration::from_secs(60);
const PARTITION_CHECK: Duration = Duration::from_secs(24 * 60 * 60);

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub cfg: Arc<Config>,
    pub shutdown: Shutdown,
    pub limiter: Arc<LoginLimiter>,
    pub live: crate::live::Hub,
    pub rooms: Arc<crate::collab::Rooms>,
    pub snapshots: Arc<crate::diag::Snapshots>,
}

impl AppState {
    pub fn new(pool: PgPool, cfg: Config) -> Self {
        AppState {
            pool: pool.clone(),
            cfg: Arc::new(cfg),
            shutdown: Shutdown::default(),
            limiter: Arc::new(LoginLimiter::default()),
            live: crate::live::Hub::default(),
            rooms: Arc::new(crate::collab::Rooms::new(pool.clone())),
            snapshots: Arc::new(crate::diag::Snapshots::new(
                (*pool.connect_options()).clone(),
            )),
        }
    }

    /// Starts background work: hourly session purge and rate-limit sweep.
    /// Deletes the sessions that have expired and closes their event streams and
    /// WebSockets; returns how many there were.
    pub async fn end_expired_sessions(&self) -> Result<usize, sqlx::Error> {
        let ended = crate::auth::session::purge_expired(&self.pool).await?;
        for session in &ended {
            self.live.close_session(session);
        }
        // Sessions that were ended from outside this process (`facets set-password`):
        // their connections are still open here.
        let open = self.live.sessions_with_connections();
        if !open.is_empty() {
            let alive: Vec<Vec<u8>> =
                sqlx::query_scalar("select token_hash from session where token_hash = any($1)")
                    .bind(&open)
                    .fetch_all(&self.pool)
                    .await?;
            for session in open.iter().filter(|s| !alive.contains(s)) {
                self.live.close_session(session);
            }
        }
        Ok(ended.len())
    }

    pub async fn start_background(&self) -> Result<()> {
        self.live.start(self.pool.clone(), self.shutdown.clone());
        // The templates that ship with the application, once. A failure is no reason not
        // to start: it is logged, and the next start tries again.
        match crate::model::templates::install_builtin(&self.pool).await {
            Ok(n) if n > 0 => tracing::info!(templates = n, "built-in templates installed"),
            Ok(_) => {}
            Err(e) => tracing::warn!(error = %e, "installing the built-in templates failed"),
        }
        crate::diag::start_watchdog(self.shutdown.clone());
        let st = self.clone();
        tokio::spawn(async move {
            // Every minute: a session that has expired loses its open connections soon.
            let mut tick = tokio::time::interval(SESSION_SWEEP);
            loop {
                tokio::select! {
                    _ = tick.tick() => {}
                    _ = st.shutdown.wait() => break,
                }
                match st.end_expired_sessions().await {
                    Ok(n) if n > 0 => tracing::info!(sessions = n, "expired sessions purged"),
                    Ok(_) => {}
                    Err(e) => tracing::warn!(error = %e, "session purge failed"),
                }
                st.limiter.sweep();
            }
        });
        let st = self.clone();
        tokio::spawn(async move {
            // At start and once a day: the monthly partitions of `message` and `op` for
            // this month and the three after it. A failure is logged and tried again the
            // next day; rows of a month without a partition go to the default partition.
            let mut tick = tokio::time::interval(PARTITION_CHECK);
            loop {
                tokio::select! {
                    _ = tick.tick() => {}
                    _ = st.shutdown.wait() => break,
                }
                // As the master: nobody else makes partitions.
                let made = async {
                    let mut tx = crate::db::begin_as(&st.pool, crate::auth::SYSTEM).await?;
                    let made = sqlx::query("select partitions_ensure(3)")
                        .execute(&mut *tx)
                        .await
                        .map(|_| ());
                    crate::db::finish(tx, made).await
                };
                if let Err(e) = made.await {
                    tracing::warn!(error = %e, "partitions_ensure failed");
                }
            }
        });
        Ok(())
    }
}

pub fn router(state: AppState) -> Router {
    let public = Router::new()
        .route("/healthz", get(healthz))
        .route("/static/{*path}", get(crate::assets::serve))
        .route(
            "/login",
            get(routes::auth::login_page).post(routes::auth::login),
        );

    use routes::{api, fragments as ui, pages};
    let protected = Router::new()
        .route("/", get(pages::home))
        .route("/s/{id}", get(pages::space))
        .route("/d/{id}", get(pages::document))
        .route("/t/{id}", get(pages::table))
        .route("/t/{id}/r/{row}", get(pages::row))
        .route("/trash", get(pages::trash))
        .route("/events", get(routes::events::events))
        .route("/ws/rt/{object}/{column}", get(routes::collab::ws))
        .route("/api/tables", get(api::tables_list))
        .route("/api/tables/{id}/schema", get(api::schema))
        .route(
            "/api/tables/{id}/rows",
            get(api::rows).post(api::create_row),
        )
        .route(
            "/api/tables/{id}/rows/{row}",
            get(api::row).patch(api::update_row).delete(api::delete_row),
        )
        .route("/api/tables/{id}/columns", post(api::add_column))
        .route(
            "/api/columns/{col}",
            patch(api::rename_column).delete(api::drop_column),
        )
        .route("/api/tables/{id}/lookup", get(api::lookup))
        .route(
            "/api/columns/{col}/choices",
            get(api::choices).post(api::add_choice),
        )
        .route("/api/columns/{col}/choices/order", post(api::order_choices))
        .route(
            "/api/choices/{id}",
            patch(api::update_choice).delete(api::remove_choice),
        )
        .route("/ui/tree/root", get(ui::tree_root))
        .route("/ui/tree/{id}", get(ui::tree_children))
        .route("/ui/nodes", post(ui::create_node))
        .route("/ui/nodes/{id}/rename", post(ui::rename))
        .route("/ui/nodes/{id}/move", post(ui::move_node))
        .route("/ui/nodes/{id}/delete", post(ui::delete))
        .route("/ui/nodes/{id}/restore", post(ui::restore))
        .route("/ui/nodes/{id}/reorder", post(ui::reorder))
        .route(
            "/ui/nodes/{id}/state",
            get(routes::tickets::state).post(ui::set_state),
        )
        .route("/k/{id}", get(routes::tickets::page))
        .route("/my/tickets", get(routes::tickets::mine))
        .route("/inbox", get(routes::inbox::page))
        .route("/inbox/{id}", get(routes::inbox::open))
        .route("/ui/inbox", get(routes::inbox::list))
        .route("/ui/inbox/read-all", post(routes::inbox::read_all))
        .route("/ui/inbox/{id}/read", post(routes::inbox::read))
        .route(
            "/ui/derive/{id}",
            get(routes::derive::dialog).post(routes::derive::make),
        )
        .route("/ui/tickets", post(routes::tickets::create))
        .route("/api/views/query", post(routes::views::query))
        .route("/api/views/{id}/data", get(routes::views::saved))
        .route("/ui/views", post(routes::views::create))
        .route("/ui/views/{id}", post(routes::views::update))
        .route("/ui/move/{id}", get(ui::move_dialog))
        .route("/ui/share/{id}", get(routes::sharing::dialog))
        .route("/ui/share/{id}/restrict", post(routes::sharing::restrict))
        .route("/ui/share/{id}/inherit", post(routes::sharing::inherit))
        .route("/ui/share/{id}/grant", post(routes::sharing::grant))
        .route("/ui/activity/{id}", get(routes::sharing::activity))
        .route(
            "/ui/messages/{id}",
            get(routes::messages::list).post(routes::messages::post),
        )
        .route("/ui/messages/{id}/changed", get(routes::messages::changed))
        .route("/ui/messages/{id}/edit", post(routes::messages::edit))
        .route("/ui/messages/{id}/delete", post(routes::messages::delete))
        .route("/f/{id}", get(routes::files::download))
        .route("/f/{id}/page", get(routes::files::page))
        .route(
            "/ui/files/{id}",
            get(routes::files::list)
                // The handler enforces MAX_UPLOAD_BYTES itself, while the body streams in.
                .post(routes::files::upload)
                .layer(axum::extract::DefaultBodyLimit::disable()),
        )
        .route("/c/{id}", get(routes::channels::page))
        .route("/ui/thread/{id}", get(routes::channels::thread))
        .route("/ui/read/{id}", post(routes::channels::read))
        .route("/ui/unread", get(routes::channels::unread))
        .route("/ui/dm", get(routes::channels::directs))
        .route("/ui/dm/new", get(routes::channels::direct_dialog))
        .route("/ui/dm/{id}", post(routes::channels::open_direct))
        .route("/ui/channels/{id}/topic", post(routes::channels::topic))
        .route("/m/{id}", get(routes::messages::permalink))
        .route("/ui/mention", get(routes::messages::mention))
        .route("/ui/refs", get(routes::refs::resolve))
        .route("/ui/embed/{id}", get(routes::refs::embed))
        .route("/ui/embed-sources", get(routes::refs::embed_sources))
        .route("/ui/embed-views/{id}", get(routes::refs::embed_views))
        .route("/v/{id}", get(routes::refs::view))
        .route("/ui/message/{id}", get(routes::messages::one))
        .route("/ui/message/{id}/source", get(routes::messages::source))
        .route("/g/{id}", get(routes::tags::page))
        .route("/ui/tags", post(routes::tags::create))
        .route("/ui/tags/options", get(routes::tags::options))
        .route("/ui/tags/line/{obj}", get(routes::tags::line))
        .route("/ui/tags/of/{obj}", post(routes::tags::set))
        .route("/ui/tags/{id}/edit", get(routes::tags::edit_dialog))
        .route("/ui/tags/{id}", post(routes::tags::update))
        .route("/templates", get(routes::templates::page))
        .route("/templates/{id}", get(routes::templates::template))
        .route("/ui/templates", get(routes::templates::gallery))
        .route(
            "/ui/templates/save/{id}",
            get(routes::templates::save_dialog).post(routes::templates::save),
        )
        .route(
            "/ui/templates/{id}/use",
            post(routes::templates::use_template),
        )
        .route("/ui/templates/{id}", post(routes::templates::update))
        .route(
            "/ui/nodes/{id}/duplicate",
            post(routes::templates::duplicate),
        )
        .route("/ui/palette", get(routes::search::palette))
        .route("/search", get(routes::search::page))
        .route("/admin/users", get(routes::admin::users))
        .route("/admin/groups", get(routes::admin::groups))
        .route("/admin/workflows", get(routes::workflows::page))
        .route("/admin/workflows/new", get(routes::workflows::new))
        .route("/admin/workflows/{id}", get(routes::workflows::edit))
        .route("/ui/admin/workflows", post(routes::workflows::save))
        .route(
            "/ui/admin/workflows/default",
            post(routes::workflows::set_default),
        )
        .route(
            "/ui/space-workflows/{id}",
            get(routes::workflows::space_dialog).post(routes::workflows::set_override),
        )
        .route("/ui/admin/users", post(routes::admin::create_user))
        .route(
            "/ui/admin/users/password",
            post(routes::admin::reset_password),
        )
        .route(
            "/ui/admin/users/deactivate",
            post(routes::admin::deactivate),
        )
        .route("/ui/admin/groups", post(routes::admin::create_group))
        .route("/ui/admin/groups/member", post(routes::admin::set_member))
        .route("/logout", post(routes::auth::logout))
        .route("/account", get(routes::auth::account_page))
        .route("/account/password", post(routes::auth::change_password))
        .fallback(not_found)
        .layer(from_fn_with_state(state.clone(), error_pages))
        .layer(from_fn_with_state(state.clone(), require_session));

    public
        .merge(protected)
        .layer(from_fn_with_state(state.clone(), csrf))
        .layer(from_fn_with_state(state.clone(), security_headers))
        .layer(from_fn_with_state(state.clone(), request_id))
        .with_state(state)
}

async fn healthz(State(st): State<AppState>) -> Result<&'static str, AppError> {
    let mut conn = crate::diag::acquire(&st.pool).await?;
    sqlx::query("select 1").execute(&mut *conn).await?;
    Ok("ok")
}

async fn not_found() -> AppError {
    AppError::NotFound
}

/// Page navigations that fail get a styled error page inside the layout; fragments and the
/// API keep their short error bodies.
async fn error_pages(State(_st): State<AppState>, req: Request, next: Next) -> Response {
    let path = req.uri().path().to_string();
    let is_page = req.method() == Method::GET
        && !path.starts_with("/ui/")
        && !path.starts_with("/api/")
        && !path.starts_with("/events")
        && !path.starts_with("/ws/");
    let (mut parts, body) = req.into_parts();
    let hx = Hx::from_request_parts(&mut parts, &())
        .await
        .unwrap_or_default();
    let user = parts.extensions.get::<CurrentUser>().cloned();
    let req = Request::from_parts(parts, body);
    let res = next.run(req).await;
    let navigation = is_page && (!hx.request || hx.boosted);
    match (res.extensions().get::<ErrorMarker>().cloned(), user) {
        (Some(marker), Some(user))
            if navigation && marker.status != axum::http::StatusCode::UNAUTHORIZED =>
        {
            let frame = views::layout::Frame {
                user: &user,
                tree: None,
                current: None,
                partial: hx.partial(),
            };
            let html = views::pages::error_page(frame, marker.status, &marker.message);
            let mut out = (marker.status, html).into_response();
            out.extensions_mut().insert(marker);
            out
        }
        _ => res,
    }
}

/// Runs the server on `listener` until `state.shutdown` is triggered.
pub async fn run(state: AppState, listener: TcpListener) -> Result<()> {
    let app = router(state.clone());
    let shutdown = state.shutdown.clone();
    axum::serve(
        listener,
        app.into_make_service_with_connect_info::<std::net::SocketAddr>(),
    )
    .with_graceful_shutdown(async move { shutdown.wait().await })
    .await?;
    Ok(())
}

/// Work after the listener has stopped: save collaborative state, close streams.
pub async fn finish(state: &AppState) {
    state.rooms.save_all().await;
}
