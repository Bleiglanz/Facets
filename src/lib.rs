//! Facets: a self-hosted team workspace.

pub mod assets;
pub mod auth;
pub mod collab;
pub mod config;
pub mod db;
pub mod diag;
pub mod error;
pub mod hub;
pub mod live;
pub mod migrate;
pub mod migrate_plan;
pub mod model;
pub mod render_cache;
pub mod routes;
pub mod server;
pub mod shutdown;
pub mod views;

pub use config::Config;
