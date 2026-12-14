//! The rules of sessions and request guards as pure functions: no database, no socket,
//! and the clock is an argument.

use axum::http::Method;
use axum_extra::extract::cookie::{Cookie, SameSite};
use base64::Engine;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use sha2::{Digest, Sha256};
use std::net::{IpAddr, SocketAddr};
use time::{Duration, OffsetDateTime};
use uuid::Uuid;

pub const COOKIE: &str = "facets_sid";
/// The response header that names the principal a fragment or JSON answer was made for,
/// and the `<meta>` of a full page that does the same.
pub const PRINCIPAL_HEADER: &str = "x-facets-principal";
pub const PRINCIPAL_META: &str = "facets-principal";
/// A session's `last_seen` and expiry are written at most this often.
pub const REFRESH_EVERY: Duration = Duration::minutes(1);

/// The cookie value for 32 random bytes: base64url without padding, 43 characters.
pub fn token_from(bytes: [u8; 32]) -> String {
    URL_SAFE_NO_PAD.encode(bytes)
}

/// What is stored of a token: its SHA-256.
pub fn token_hash(token: &str) -> Vec<u8> {
    Sha256::digest(token.as_bytes()).to_vec()
}

/// When a session used at `now` ends.
pub fn expires_at(now: OffsetDateTime, ttl_days: i64) -> OffsetDateTime {
    now.saturating_add(Duration::days(ttl_days.clamp(0, 36_500)))
}

/// A session is over from the instant of its expiry on.
pub fn is_expired(expires_at: OffsetDateTime, now: OffsetDateTime) -> bool {
    expires_at <= now
}

/// Sessions last seen before this instant are refreshed by a request at `now`.
pub fn refresh_before(now: OffsetDateTime) -> OffsetDateTime {
    now.saturating_sub(REFRESH_EVERY)
}

/// Whether a request at `now` slides the session forward: only when the last refresh is
/// more than a minute old, so that a burst of requests writes the row once.
pub fn refresh_due(last_seen: OffsetDateTime, now: OffsetDateTime) -> bool {
    last_seen < refresh_before(now)
}

pub fn session_cookie(token: String, secure: bool, ttl_days: i64) -> Cookie<'static> {
    Cookie::build((COOKIE, token))
        .http_only(true)
        .same_site(SameSite::Lax)
        .path("/")
        .secure(secure)
        .max_age(Duration::days(ttl_days))
        .build()
}

pub fn removal_cookie(secure: bool) -> Cookie<'static> {
    let mut c = Cookie::build((COOKIE, ""))
        .http_only(true)
        .same_site(SameSite::Lax)
        .path("/")
        .secure(secure)
        .build();
    c.make_removal();
    c
}

/// Reduces a URL to its origin: scheme, host and port, no trailing slash or path.
pub fn origin_of(url: &str) -> Option<String> {
    let url = url.trim();
    let (scheme, rest) = url.split_once("://")?;
    if scheme != "http" && scheme != "https" {
        return None;
    }
    let host = rest.split(['/', '?', '#']).next().unwrap_or_default();
    if host.is_empty()
        || host.contains(['@', '\\'])
        || host.chars().any(|c| c.is_whitespace() || c.is_control())
    {
        return None;
    }
    Some(format!("{scheme}://{}", host.to_ascii_lowercase()))
}

/// True when a request comes from the public origin: by its `Origin`, or, when it has
/// none, by its `Referer`. With an `Origin` the `Referer` is not consulted; without
/// either the request is refused.
pub fn origin_ok(origin: Option<&str>, referer: Option<&str>, public_url: &str) -> bool {
    match (origin, referer) {
        (Some(origin), _) => origin.eq_ignore_ascii_case(public_url),
        (None, Some(referer)) => {
            origin_of(referer).is_some_and(|o| o.eq_ignore_ascii_case(public_url))
        }
        (None, None) => false,
    }
}

/// Methods that change nothing need no origin check.
pub fn is_safe(method: &Method) -> bool {
    matches!(*method, Method::GET | Method::HEAD | Method::OPTIONS)
}

/// How a request without a valid session is answered.
#[derive(Debug, PartialEq, Eq)]
pub enum Unauthenticated {
    /// 401; for an htmx request with the header that sends the browser to the login page.
    Status { hx_redirect: bool },
    /// A page was asked for: to the login page, which leads back afterwards.
    Redirect(String),
}

/// Fragments, API calls, the event stream, WebSockets and everything that is not a GET
/// get 401 (their caller is a script, which sends the browser to `/login`); a page gets
/// a redirect that remembers where it wanted to go.
pub fn unauthenticated(method: &Method, path_and_query: &str, hx_request: bool) -> Unauthenticated {
    let path = path_and_query.split('?').next().unwrap_or_default();
    let is_api = path.starts_with("/ui/")
        || path.starts_with("/api/")
        || path.starts_with("/events")
        || path.starts_with("/ws/")
        || hx_request;
    if is_api || *method != Method::GET {
        return Unauthenticated::Status {
            hx_redirect: hx_request,
        };
    }
    Unauthenticated::Redirect(if path_and_query == "/" || path_and_query.is_empty() {
        "/login".to_string()
    } else {
        format!("/login?next={}", urlencode(path_and_query))
    })
}

pub fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b'/' => {
                out.push(b as char)
            }
            _ => out.push_str(&format!("%{b:02X}")),
        }
    }
    out
}

/// Only local paths are followed after login.
pub fn safe_next(next: &str) -> &str {
    if next.starts_with('/')
        && !next.starts_with("//")
        && !next.starts_with("/\\")
        && !next.chars().any(|c| c.is_control())
    {
        next
    } else {
        "/"
    }
}

/// The client address: the peer of the connection. Only when the installation says that
/// it runs behind a reverse proxy (`trust_forwarded`), the last X-Forwarded-For entry,
/// which the proxy appended, is the client. Without that setting the header is whatever
/// the client sent and is ignored: it must not choose the address its attempts count for.
pub fn client_ip(peer: SocketAddr, forwarded_for: Option<&str>, trust_forwarded: bool) -> IpAddr {
    if trust_forwarded
        && let Some(ip) = forwarded_for
            .and_then(|v| v.rsplit(',').next())
            .and_then(|v| v.trim().parse().ok())
    {
        return ip;
    }
    peer.ip()
}

/// The principal-mismatch rule (implementation3.md section 1.2). A page states the
/// principal it was made for, and every later answer states its own; when both are known
/// and differ, the session behind the page has changed and what the page shows belongs
/// to someone else. An answer that states no principal (a static file, an error from a
/// proxy) says nothing either way.
pub fn principal_mismatch(page: Option<Uuid>, answer: Option<Uuid>) -> bool {
    matches!((page, answer), (Some(p), Some(a)) if p != a)
}

/// Signing in while the browser still holds a valid session of someone else ends that
/// session; a session of the same principal stays (another tab keeps working).
pub fn replaces_session(existing: Option<Uuid>, signing_in: Uuid) -> bool {
    principal_mismatch(existing, Some(signing_in))
}

#[cfg(test)]
#[path = "rules_tests.rs"]
mod tests;
