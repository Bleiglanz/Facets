//! Facets: a self-hosted team workspace.

pub mod auth;
pub mod config;
pub mod db;
pub mod migrate;
pub mod server;
pub mod shutdown;

pub use config::Config;
