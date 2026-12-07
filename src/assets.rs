//! Embedded static assets with content-hashed names and a long cache lifetime.

use axum::extract::Path;
use axum::http::{HeaderValue, StatusCode, header};
use axum::response::{IntoResponse, Response};
use std::collections::HashMap;
use std::sync::LazyLock;

mod embedded {
    include!(concat!(env!("OUT_DIR"), "/assets.rs"));
}

mod icons {
    include!(concat!(env!("OUT_DIR"), "/icons.rs"));
}

pub use icons::icon_body;

static FILES: LazyLock<HashMap<&'static str, &'static [u8]>> =
    LazyLock::new(|| embedded::FILES.iter().copied().collect());

static MANIFEST: LazyLock<HashMap<String, String>> =
    LazyLock::new(|| serde_json::from_str(embedded::MANIFEST).unwrap_or_default());

/// The URL of a logical asset ("app.js", "app.css", "theme.js").
pub fn url(name: &str) -> String {
    match MANIFEST.get(name) {
        Some(file) => format!("/static/{file}"),
        None => format!("/static/{name}"),
    }
}

fn content_type(path: &str) -> &'static str {
    match path.rsplit('.').next() {
        Some("js") => "text/javascript; charset=utf-8",
        Some("css") => "text/css; charset=utf-8",
        Some("svg") => "image/svg+xml",
        Some("woff2") => "font/woff2",
        Some("png") => "image/png",
        Some("json") => "application/json",
        _ => "application/octet-stream",
    }
}

pub async fn serve(Path(path): Path<String>) -> Response {
    match FILES.get(path.as_str()) {
        Some(bytes) => {
            let mut res = (*bytes).into_response();
            let h = res.headers_mut();
            h.insert(
                header::CONTENT_TYPE,
                HeaderValue::from_static(content_type(&path)),
            );
            h.insert(
                header::CACHE_CONTROL,
                HeaderValue::from_static("public, max-age=31536000, immutable"),
            );
            res
        }
        None => (StatusCode::NOT_FOUND, "not found").into_response(),
    }
}
