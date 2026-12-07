//! Application state, router and the serve loop.

use crate::config::Config;
use crate::db::AppError;
use crate::shutdown::Shutdown;
use anyhow::Result;
use axum::Router;
use axum::extract::State;
use axum::routing::get;
use sqlx::PgPool;
use std::sync::Arc;
use tokio::net::TcpListener;

#[derive(Clone)]
pub struct AppState {
    pub pool: PgPool,
    pub cfg: Arc<Config>,
    pub shutdown: Shutdown,
}

impl AppState {
    pub fn new(pool: PgPool, cfg: Config) -> Self {
        AppState {
            pool,
            cfg: Arc::new(cfg),
            shutdown: Shutdown::default(),
        }
    }
}

impl AppState {
    /// Starts background work: the change listener and periodic cleanup.
    pub async fn start_background(&self) -> Result<()> {
        Ok(())
    }
}

pub fn router(state: AppState) -> Router {
    Router::new()
        .route("/healthz", get(healthz))
        .with_state(state)
}

async fn healthz(State(st): State<AppState>) -> Result<&'static str, AppError> {
    sqlx::query("select 1").execute(&st.pool).await?;
    Ok("ok")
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
pub async fn finish(_state: &AppState) {}
