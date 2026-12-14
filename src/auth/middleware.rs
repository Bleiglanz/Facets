//! Request middleware: request id, security headers, CSRF origin check, sessions with the
//! per-request transaction.

use super::{rules, session};
use crate::db::{self, AppError, ErrorMarker, TxSlot};
use crate::server::AppState;
use axum::extract::{FromRequestParts, Request, State};
use axum::http::StatusCode;
use axum::http::header::{self, HeaderMap, HeaderValue};
use axum::http::request::Parts;
use axum::middleware::Next;
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::cookie::{Cookie, CookieJar};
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

/// Sessions a handler ended (by the hash of their token). A handler puts this into its
/// response; once the request's transaction is committed, the event streams and
/// WebSockets of those sessions are closed. Not before: a page whose stream closes asks
/// at once whether it is still signed in, and must not find the session still there.
#[derive(Clone, Debug, Default)]
pub struct EndedSessions(pub Vec<Vec<u8>>);

impl EndedSessions {
    /// Attaches the ended sessions to a response.
    pub fn attach(self, mut res: Response) -> Response {
        res.extensions_mut().insert(self);
        res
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
    // How long the request waited for a database connection; read by the load test.
    if let Ok(v) =
        HeaderValue::from_str(&format!("pool;dur={:.1}", pool_wait.as_secs_f64() * 1000.0))
    {
        res.headers_mut().insert("server-timing", v);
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
    let text = |name| {
        headers
            .get(name)
            .and_then(|v: &HeaderValue| v.to_str().ok())
    };
    // A header that is present but not text is a malformed value, not a missing one.
    if headers.contains_key(header::ORIGIN) && text(header::ORIGIN).is_none() {
        return false;
    }
    rules::origin_ok(text(header::ORIGIN), text(header::REFERER), public_url)
}

/// CSRF: every state-changing request (anything but GET/HEAD) must come from the public origin.
pub async fn csrf(State(st): State<AppState>, req: Request, next: Next) -> Response {
    if !rules::is_safe(req.method()) && !origin_ok(req.headers(), &st.cfg.public_url) {
        return AppError::Forbidden.into_response();
    }
    next.run(req).await
}

/// How a request without a valid session is answered.
fn unauthenticated(req: &Request) -> Response {
    let target = req
        .uri()
        .path_and_query()
        .map(|p| p.as_str())
        .unwrap_or("/");
    let hx = req.headers().contains_key("hx-request");
    match rules::unauthenticated(req.method(), target, hx) {
        rules::Unauthenticated::Status { hx_redirect } => {
            let mut res = AppError::Unauthorized.into_response();
            if hx_redirect {
                res.headers_mut()
                    .insert("hx-redirect", HeaderValue::from_static("/login"));
            }
            res
        }
        rules::Unauthenticated::Redirect(to) => Redirect::to(&to).into_response(),
    }
}

pub use rules::urlencode;

pub fn session_cookie(token: String, st: &AppState) -> Cookie<'static> {
    rules::session_cookie(token, st.cfg.secure_cookies(), st.cfg.session_ttl_days)
}

pub fn removal_cookie(st: &AppState) -> Cookie<'static> {
    rules::removal_cookie(st.cfg.secure_cookies())
}

/// The largest request body that is read into memory (forms and JSON). Uploads are
/// multipart and are read by their route, which limits them itself.
pub const MAX_BODY: usize = 2 * 1024 * 1024;

/// How long a client may take to send its body.
pub const BODY_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(10);

/// Reads the body of a request before anything else is done for it. A request holds a
/// database connection from its first query to its answer; a client that sends its
/// headers and then nothing must not hold one while the server waits for the rest.
/// Multipart bodies stay as they are: only the upload route reads them, and it gives its
/// connection back while it does.
async fn with_body_read(req: Request) -> Result<Request, Response> {
    let multipart = req
        .headers()
        .get(header::CONTENT_TYPE)
        .and_then(|v| v.to_str().ok())
        .is_some_and(|v| {
            v.trim_start()
                .to_ascii_lowercase()
                .starts_with("multipart/form-data")
        });
    if multipart {
        return Ok(req);
    }
    let (parts, body) = req.into_parts();
    match tokio::time::timeout(BODY_TIMEOUT, axum::body::to_bytes(body, MAX_BODY)).await {
        Ok(Ok(bytes)) => Ok(Request::from_parts(parts, axum::body::Body::from(bytes))),
        Ok(Err(_)) => Err(StatusCode::PAYLOAD_TOO_LARGE.into_response()),
        Err(_) => Err(StatusCode::REQUEST_TIMEOUT.into_response()),
    }
}

/// Resolves the session, begins the request transaction with the principal set, runs the
/// handler, then commits on success and rolls back otherwise.
pub async fn require_session(
    State(st): State<AppState>,
    jar: CookieJar,
    req: Request,
    next: Next,
) -> Response {
    let Some(token) = jar.get(session::COOKIE).map(|c| c.value().to_string()) else {
        return unauthenticated(&req);
    };
    let mut req = match with_body_read(req).await {
        Ok(req) => req,
        Err(res) => return res,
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
    // Every answer says whom it was made for; the page compares (section 1.2).
    if let Ok(v) = HeaderValue::from_str(&principal.to_string()) {
        res.headers_mut().insert(rules::PRINCIPAL_HEADER, v);
    }
    let ended = res.extensions_mut().remove::<EndedSessions>();

    let mut touched = false;
    let mut committed = false;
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
            committed = true;
        } else {
            let _ = tx.rollback().await;
        }
    }
    if committed && let Some(EndedSessions(sessions)) = ended {
        for s in &sessions {
            st.live.close_session(s);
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
