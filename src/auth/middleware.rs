//! Request middleware: request id, security headers, CSRF origin check, sessions with the
//! per-request transaction.

use super::session;
use crate::db::{self, AppError, ErrorMarker, TxSlot};
use crate::server::AppState;
use axum::extract::{FromRequestParts, Request, State};
use axum::http::header::{self, HeaderMap, HeaderValue};
use axum::http::request::Parts;
use axum::http::{Method, StatusCode};
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::cookie::{Cookie, CookieJar, SameSite};
use uuid::Uuid;

/// The signed-in principal of a request.
#[derive(Clone, Debug)]
pub struct CurrentUser {
    pub id: Uuid,
    pub name: String,
    pub is_master: bool,
    /// The raw session token, for logout and "end other sessions".
    pub token: String,
}

impl<S: Send + Sync> FromRequestParts<S> for CurrentUser {
    type Rejection = AppError;
    async fn from_request_parts(parts: &mut Parts, _: &S) -> Result<Self, AppError> {
        parts
            .extensions
            .get::<CurrentUser>()
            .cloned()
            .ok_or(AppError::Unauthorized)
    }
}

/// Request id, put into the extensions, the tracing span and the response.
#[derive(Clone, Debug)]
pub struct RequestId(pub String);

pub async fn request_id(State(st): State<AppState>, mut req: Request, next: Next) -> Response {
    let id = Uuid::new_v4().simple().to_string()[..12].to_string();
    req.extensions_mut().insert(RequestId(id.clone()));
    let method = req.method().clone();
    let path = req.uri().path().to_string();
    let span = tracing::info_span!("request", id = %id, %method, %path);
    let start = std::time::Instant::now();
    let run =
        crate::diag::with_request(tracing::Instrument::instrument(next.run(req), span.clone()));
    tokio::pin!(run);
    // A request that is still running after a second gets a database activity snapshot.
    let (mut res, pool_wait) = tokio::select! {
        out = &mut run => out,
        _ = tokio::time::sleep(crate::diag::SLOW_REQUEST) => {
            st.snapshots.take(&st.pool, &format!("{id} {method} {path}"));
            run.await
        }
    };
    let status = res.status();
    let ms = start.elapsed().as_millis() as u64;
    let pool_wait_ms = pool_wait.as_millis() as u64;
    span.in_scope(|| {
        if status.is_server_error() {
            tracing::error!(status = status.as_u16(), ms, pool_wait_ms, "request failed");
        } else if start.elapsed() >= crate::diag::SLOW_REQUEST {
            tracing::warn!(status = status.as_u16(), ms, pool_wait_ms, "slow request");
        } else {
            tracing::info!(status = status.as_u16(), ms, pool_wait_ms, "request");
        }
    });
    if let Ok(v) = HeaderValue::from_str(&id) {
        res.headers_mut().insert("x-request-id", v);
    }
    res
}

/// Security headers on every response.
pub async fn security_headers(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let mut res = next.run(req).await;
    let csp = format!(
        "default-src 'self'; script-src 'self'; style-src 'self' 'unsafe-inline'; \
         img-src 'self' data:; connect-src 'self' {}; frame-ancestors 'none'; \
         base-uri 'self'; form-action 'self'",
        st.cfg.ws_origin()
    );
    let h = res.headers_mut();
    // A handler may have set a stricter policy of its own (uploaded files).
    if !h.contains_key(header::CONTENT_SECURITY_POLICY)
        && let Ok(v) = HeaderValue::from_str(&csp)
    {
        h.insert(header::CONTENT_SECURITY_POLICY, v);
    }
    h.insert(
        header::X_CONTENT_TYPE_OPTIONS,
        HeaderValue::from_static("nosniff"),
    );
    h.insert(
        header::REFERRER_POLICY,
        HeaderValue::from_static("same-origin"),
    );
    res
}

/// True when the request's Origin (or, without one, its Referer) is the public origin.
pub fn origin_ok(headers: &HeaderMap, public_url: &str) -> bool {
    if let Some(origin) = headers.get(header::ORIGIN).and_then(|v| v.to_str().ok()) {
        return origin.eq_ignore_ascii_case(public_url);
    }
    if let Some(referer) = headers.get(header::REFERER).and_then(|v| v.to_str().ok()) {
        return crate::config::normalize_origin(referer)
            .is_ok_and(|o| o.eq_ignore_ascii_case(public_url));
    }
    false
}

/// CSRF: every state-changing request (anything but GET/HEAD) must come from the public origin.
pub async fn csrf(State(st): State<AppState>, req: Request, next: Next) -> Response {
    let safe = matches!(*req.method(), Method::GET | Method::HEAD | Method::OPTIONS);
    if !safe && !origin_ok(req.headers(), &st.cfg.public_url) {
        return AppError::Forbidden.into_response();
    }
    next.run(req).await
}

/// How a request without a valid session is answered.
fn unauthenticated(req: &Request) -> Response {
    let path = req.uri().path();
    let is_api = path.starts_with("/ui/")
        || path.starts_with("/api/")
        || path.starts_with("/events")
        || path.starts_with("/ws/")
        || req.headers().contains_key("hx-request");
    if is_api || req.method() != Method::GET {
        let mut res = AppError::Unauthorized.into_response();
        if req.headers().contains_key("hx-request") {
            res.headers_mut()
                .insert("hx-redirect", HeaderValue::from_static("/login"));
        }
        return res;
    }
    let next = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str())
        .unwrap_or("/");
    let target = if next == "/" {
        "/login".to_string()
    } else {
        format!("/login?next={}", urlencode(next))
    };
    Redirect::to(&target).into_response()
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

pub fn session_cookie(token: String, st: &AppState) -> Cookie<'static> {
    Cookie::build((session::COOKIE, token))
        .http_only(true)
        .same_site(SameSite::Lax)
        .path("/")
        .secure(st.cfg.secure_cookies())
        .max_age(time::Duration::days(st.cfg.session_ttl_days))
        .build()
}

pub fn removal_cookie(st: &AppState) -> Cookie<'static> {
    let mut c = Cookie::build((session::COOKIE, ""))
        .http_only(true)
        .same_site(SameSite::Lax)
        .path("/")
        .secure(st.cfg.secure_cookies())
        .build();
    c.make_removal();
    c
}

/// Resolves the session, begins the request transaction with the principal set, runs the
/// handler, then commits on success and rolls back otherwise.
pub async fn require_session(
    State(st): State<AppState>,
    jar: CookieJar,
    mut req: Request,
    next: Next,
) -> Response {
    let Some(token) = jar.get(session::COOKIE).map(|c| c.value().to_string()) else {
        return unauthenticated(&req);
    };
    let mut tx = match crate::diag::begin(&st.pool).await {
        Ok(tx) => tx,
        Err(e) => return AppError::from(e).into_response(),
    };
    let principal = match session::lookup(&mut tx, &token).await {
        Ok(Some(p)) => p,
        Ok(None) => {
            let _ = tx.rollback().await;
            let mut res = unauthenticated(&req);
            if let Ok(v) = HeaderValue::from_str(&removal_cookie(&st).to_string()) {
                res.headers_mut().append(header::SET_COOKIE, v);
            }
            return res;
        }
        Err(e) => {
            let _ = tx.rollback().await;
            return AppError::from(e).into_response();
        }
    };
    let setup = async {
        db::set_principal(&mut tx, principal).await?;
        let name: Option<String> = sqlx::query_scalar(
            "select p.name from principal p join object o on o.id = p.object_id
             where p.object_id = $1 and o.deleted_at is null",
        )
        .bind(principal)
        .fetch_optional(&mut *tx)
        .await?;
        Ok::<_, sqlx::Error>(name)
    };
    let name = match setup.await {
        Ok(v) => v,
        Err(e) => {
            let _ = tx.rollback().await;
            return AppError::from(e).into_response();
        }
    };
    let Some(name) = name else {
        // The principal was deactivated.
        let _ = tx.rollback().await;
        return unauthenticated(&req);
    };
    let user = CurrentUser {
        id: principal,
        name,
        is_master: principal == super::SYSTEM,
        token: token.clone(),
    };
    let slot = TxSlot::new(tx);
    req.extensions_mut().insert(slot.clone());
    req.extensions_mut().insert(user);

    let mut res = next.run(req).await;

    let mut touched = false;
    if let Some(mut tx) = slot.take().await {
        let ok = res.status().is_success() || res.status().is_redirection();
        let ok = ok && res.extensions().get::<ErrorMarker>().is_none();
        if ok {
            // The sliding expiry is refreshed last, right before the commit: the update
            // locks the session row, and the session's other requests must not wait for
            // this one's handler behind that lock.
            let end = async {
                touched = session::touch(&mut tx, &token, st.cfg.session_ttl_days).await?;
                Ok::<_, sqlx::Error>(())
            }
            .await;
            if let Err(e) = db::finish(tx, end).await {
                return AppError::from(e).into_response();
            }
        } else {
            let _ = tx.rollback().await;
        }
    }
    if touched
        && res.status() != StatusCode::UNAUTHORIZED
        && let Ok(v) = HeaderValue::from_str(&session_cookie(token, &st).to_string())
    {
        res.headers_mut().append(header::SET_COOKIE, v);
    }
    res
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn origin_check() {
        let mut h = HeaderMap::new();
        assert!(!origin_ok(&h, "http://localhost:8080"));
        h.insert(
            header::REFERER,
            HeaderValue::from_static("http://localhost:8080/d/1"),
        );
        assert!(origin_ok(&h, "http://localhost:8080"));
        h.insert(
            header::ORIGIN,
            HeaderValue::from_static("http://evil.example"),
        );
        assert!(!origin_ok(&h, "http://localhost:8080"));
    }

    #[test]
    fn url_encoding() {
        assert_eq!(urlencode("/d/1?x=a b"), "/d/1%3Fx%3Da%20b");
    }
}
