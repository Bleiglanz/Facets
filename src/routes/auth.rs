//! Login, logout and the account page.

use super::{Hx, frame};
use crate::auth::middleware::{EndedSessions, removal_cookie, session_cookie};
use crate::auth::rules::{self, safe_next};
use crate::auth::{CurrentUser, password, session};
use crate::db::{AppError, AppResult, Db};
use crate::server::AppState;
use crate::views::account::{self, Notice};
use axum::Form;
use axum::extract::{ConnectInfo, Query, State};
use axum::http::{HeaderMap, StatusCode};
use axum::response::{IntoResponse, Redirect, Response};
use axum_extra::extract::cookie::CookieJar;
use serde::Deserialize;
use std::net::{IpAddr, SocketAddr};
use uuid::Uuid;

#[derive(Deserialize, Default)]
pub struct NextQuery {
    #[serde(default)]
    next: String,
}

/// The client address of a request (see `rules::client_ip`).
pub fn client_ip(peer: SocketAddr, headers: &HeaderMap, trust_forwarded: bool) -> IpAddr {
    let forwarded = headers.get("x-forwarded-for").and_then(|v| v.to_str().ok());
    rules::client_ip(peer, forwarded, trust_forwarded)
}

/// The longest name a login is tried with. Longer input names nobody, and is not kept.
pub const MAX_USERNAME: usize = 200;

fn too_many(wait: std::time::Duration) -> String {
    let minutes = wait.as_secs().div_ceil(60).max(1);
    format!(
        "Too many failed attempts. Try again in {minutes} minute{}.",
        if minutes == 1 { "" } else { "s" }
    )
}

pub async fn login_page(
    State(st): State<AppState>,
    jar: CookieJar,
    Query(q): Query<NextQuery>,
) -> AppResult<Response> {
    // Already signed in: go on.
    if let Some(token) = jar.get(session::COOKIE).map(|c| c.value().to_string()) {
        let mut conn = crate::diag::acquire(&st.pool).await?;
        if session::lookup(&mut conn, &token).await?.is_some() {
            return Ok(Redirect::to(safe_next(&q.next)).into_response());
        }
    }
    Ok(account::login("", &q.next, None).into_response())
}

#[derive(Deserialize)]
pub struct LoginForm {
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: String,
    #[serde(default)]
    next: String,
}

pub const LOGIN_FAILED: &str = "Incorrect username or password.";

pub async fn login(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    jar: CookieJar,
    Form(f): Form<LoginForm>,
) -> AppResult<Response> {
    let username = f.username.trim().to_string();
    // No principal has a name this long: refused before it is remembered or looked up.
    if username.chars().count() > MAX_USERNAME {
        return Ok((
            StatusCode::UNAUTHORIZED,
            account::login("", &f.next, Some(LOGIN_FAILED)),
        )
            .into_response());
    }
    let ip = client_ip(peer, &headers, st.cfg.trust_forwarded_for);
    // The attempt is counted before the password is looked at, so that attempts made at
    // the same moment cannot all pass the limit; a success forgets them.
    if let Err(wait) = st.limiter.attempt(&username, ip) {
        return Ok((
            StatusCode::TOO_MANY_REQUESTS,
            account::login(&username, &f.next, Some(&too_many(wait))),
        )
            .into_response());
    }

    // Look up, verify and create the session in three steps: no connection is held while
    // the password is hashed.
    let mut tx = crate::diag::begin(&st.pool).await?;
    let found = sqlx::query_as("select principal_id, password_hash from auth_lookup($1)")
        .bind(&username)
        .fetch_optional(&mut *tx)
        .await;
    let found: Option<(Uuid, String)> = crate::db::finish(tx, found).await?;
    let (principal, hash) = match &found {
        Some((p, h)) => (Some(*p), h.clone()),
        None => (None, password::DUMMY_HASH.clone()),
    };
    let ok = password::verify_async(f.password.clone(), hash).await && principal.is_some();
    let Some(principal) = principal.filter(|_| ok) else {
        return Ok((
            StatusCode::UNAUTHORIZED,
            account::login(&username, &f.next, Some(LOGIN_FAILED)),
        )
            .into_response());
    };
    st.limiter.clear(&username, ip);
    // A browser that still holds a valid session of someone else: that session ends
    // here, and its open pages are told (section 1.2). A session of the same person stays;
    // another tab keeps working.
    let held = jar.get(session::COOKIE).map(|c| c.value().to_string());
    let mut tx = crate::diag::begin(&st.pool).await?;
    let work = async {
        let mut replaced = None;
        if let Some(old) = &held {
            let existing = session::lookup(&mut tx, old).await?;
            if rules::replaces_session(existing, principal) {
                session::delete(&mut tx, old).await?;
                replaced = Some(session::token_hash(old));
            }
        }
        let token = session::create(&mut tx, principal, st.cfg.session_ttl_days).await?;
        Ok::<_, sqlx::Error>((token, replaced))
    }
    .await;
    let (token, replaced) = crate::db::finish(tx, work).await?;
    if let Some(old) = replaced {
        st.live.close_session(&old);
    }
    tracing::info!(principal = %principal, "signed in");
    let jar = jar.add(session_cookie(token, &st));
    Ok((jar, Redirect::to(safe_next(&f.next))).into_response())
}

pub async fn logout(
    State(st): State<AppState>,
    db: Db,
    user: CurrentUser,
    jar: CookieJar,
) -> AppResult<Response> {
    session::delete(&mut *db.conn().await?, &user.token).await?;
    let jar = jar.add(removal_cookie(&st));
    let ended = EndedSessions(vec![session::token_hash(&user.token)]);
    Ok(ended.attach((jar, Redirect::to("/login")).into_response()))
}

pub async fn account_page(db: Db, user: CurrentUser, hx: Hx) -> AppResult<Response> {
    let f = frame(&db, &user, hx, None, &[]).await?;
    Ok(account::account(f, Notice::None).into_response())
}

#[derive(Deserialize)]
pub struct PasswordForm {
    #[serde(default)]
    current: String,
    #[serde(default)]
    new: String,
    #[serde(default)]
    confirm: String,
}

pub async fn change_password(
    State(st): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Form(f): Form<PasswordForm>,
) -> AppResult<Response> {
    // Guesses of the current password count like failed logins of this user.
    let ip = client_ip(peer, &headers, st.cfg.trust_forwarded_for);
    if let Err(wait) = st.limiter.attempt(&user.name, ip) {
        let fr = frame(&db, &user, hx, None, &[]).await?;
        let page = account::account(fr, Notice::Error(&too_many(wait)));
        return Ok((StatusCode::TOO_MANY_REQUESTS, page).into_response());
    }
    let problem = if f.new.chars().count() < 10 {
        Some("The new password must have at least 10 characters.")
    } else if f.new != f.confirm {
        Some("The new passwords do not match.")
    } else {
        None
    };
    let current_hash: Option<String> =
        sqlx::query_scalar("select password_hash from auth_lookup($1)")
            .bind(&user.name)
            .fetch_optional(&mut *db.conn().await?)
            .await?;
    // Hashing is slow and is not database work: the transaction ends before it and a new
    // one begins after it.
    db.pause().await?;
    let current_ok = match current_hash {
        Some(h) => password::verify_async(f.current.clone(), h).await,
        None => false,
    };
    let hash = match (current_ok, problem) {
        (true, None) => Some(password::hash_async(f.new).await?),
        _ => None,
    };
    db.resume(&st.pool, user.id).await?;
    let problem = if !current_ok {
        Some("The current password is not correct.")
    } else {
        st.limiter.clear(&user.name, ip);
        problem
    };
    if let Some(p) = problem {
        let fr = frame(&db, &user, hx, None, &[]).await?;
        // 200 so htmx swaps the page with the message; nothing was written.
        return Ok(account::account(fr, Notice::Error(p)).into_response());
    }
    let hash = hash.ok_or_else(|| AppError::internal("password was not hashed"))?;
    let ended = {
        let mut conn = db.conn().await?;
        sqlx::query("select auth_set_password($1, $2)")
            .bind(user.id)
            .bind(&hash)
            .execute(&mut *conn)
            .await?;
        session::delete_others(&mut conn, user.id, Some(&user.token)).await?
    };
    let fr = frame(&db, &user, hx, None, &[]).await?;
    let page = account::account(
        fr,
        Notice::Success("Password changed. Your other sessions have been signed out."),
    );
    Ok(EndedSessions(ended).attach(page.into_response()))
}

/// 401 for anything else that needs a session but has none (used by tests and htmx).
pub async fn unauthorized() -> AppError {
    AppError::Unauthorized
}
