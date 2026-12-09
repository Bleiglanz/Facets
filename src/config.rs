//! Environment configuration (documented in `.env.example`).

use anyhow::{Context, Result, bail};
use std::net::SocketAddr;

#[derive(Clone, Debug)]
pub struct Config {
    /// Connection for the running application (role `facets_app`).
    pub database_url: String,
    /// Connection for migrations (role `facets_owner`). Optional at run time.
    pub migrate_database_url: Option<String>,
    pub bind_addr: SocketAddr,
    /// The public origin, e.g. `https://facets.example.com`, without a trailing slash.
    pub public_url: String,
    pub session_ttl_days: i64,
    pub log_json: bool,
    pub db_max_connections: u32,
    /// Where uploaded files are stored, content-addressed.
    pub files_dir: std::path::PathBuf,
    /// The largest upload accepted, in bytes.
    pub max_upload_bytes: u64,
}

/// The default upload limit: 25 MB.
pub const DEFAULT_MAX_UPLOAD_BYTES: u64 = 25 * 1024 * 1024;

impl Config {
    pub fn from_env() -> Result<Self> {
        Self::from_vars(|k| std::env::var(k).ok())
    }

    /// The configuration from any source of variables; unset and blank are the same.
    pub fn from_vars(get: impl Fn(&str) -> Option<String>) -> Result<Self> {
        let var = |k: &str| get(k).filter(|v| !v.trim().is_empty());
        let database_url = var("DATABASE_URL").context("DATABASE_URL is not set")?;
        let public_url = var("PUBLIC_URL").unwrap_or_else(|| "http://localhost:8080".into());
        let log_json = match var("LOG_FORMAT").as_deref() {
            None | Some("text") => false,
            Some("json") => true,
            Some(other) => bail!("LOG_FORMAT must be text or json, not {other:?}"),
        };
        Ok(Config {
            database_url,
            migrate_database_url: var("MIGRATE_DATABASE_URL"),
            bind_addr: var("BIND_ADDR")
                .unwrap_or_else(|| "0.0.0.0:8080".into())
                .parse()
                .context("BIND_ADDR is not a socket address")?,
            public_url: normalize_origin(&public_url)?,
            session_ttl_days: var("SESSION_TTL_DAYS")
                .map(|v| v.parse())
                .transpose()
                .context("SESSION_TTL_DAYS is not a number")?
                .unwrap_or(14),
            log_json,
            db_max_connections: var("DB_MAX_CONNECTIONS")
                .map(|v| v.parse())
                .transpose()
                .context("DB_MAX_CONNECTIONS is not a number")?
                .unwrap_or(20),
            files_dir: var("FILES_DIR")
                .unwrap_or_else(|| "data/files".into())
                .into(),
            max_upload_bytes: var("MAX_UPLOAD_BYTES")
                .map(|v| v.parse())
                .transpose()
                .context("MAX_UPLOAD_BYTES is not a number")?
                .unwrap_or(DEFAULT_MAX_UPLOAD_BYTES),
        })
    }

    pub fn secure_cookies(&self) -> bool {
        self.public_url.starts_with("https://")
    }

    /// The WebSocket form of the public origin, for the CSP `connect-src`.
    pub fn ws_origin(&self) -> String {
        if let Some(rest) = self.public_url.strip_prefix("https://") {
            format!("wss://{rest}")
        } else if let Some(rest) = self.public_url.strip_prefix("http://") {
            format!("ws://{rest}")
        } else {
            self.public_url.clone()
        }
    }
}

/// Reduces a URL to its origin: scheme, host and port, no trailing slash or path.
pub fn normalize_origin(url: &str) -> Result<String> {
    let url = url.trim();
    let (scheme, rest) = url
        .split_once("://")
        .context("PUBLIC_URL must start with http:// or https://")?;
    if scheme != "http" && scheme != "https" {
        bail!("PUBLIC_URL must start with http:// or https://");
    }
    let host = rest.split('/').next().unwrap_or_default();
    if host.is_empty() {
        bail!("PUBLIC_URL has no host");
    }
    Ok(format!("{scheme}://{}", host.to_ascii_lowercase()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_is_normalized() {
        assert_eq!(
            normalize_origin("https://Facets.example.com/").unwrap(),
            "https://facets.example.com"
        );
        assert_eq!(
            normalize_origin("http://localhost:8080/x/y").unwrap(),
            "http://localhost:8080"
        );
        assert!(normalize_origin("ftp://x").is_err());
    }
}
