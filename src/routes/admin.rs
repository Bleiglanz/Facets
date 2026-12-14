//! User and group management. Only the master reaches these routes (404 for everyone
//! else); the database functions refuse everyone else as well.

use super::{Hx, frame};
use crate::auth::{CurrentUser, password};
use crate::db::{AppError, AppResult, Db};
use crate::model::admin;
use crate::server::AppState;
use crate::views::admin as v;
use axum::Form;
use axum::extract::State;
use axum::response::{IntoResponse, Response};
use serde::Deserialize;
use uuid::Uuid;

fn master(user: &CurrentUser) -> AppResult<()> {
    if user.is_master {
        Ok(())
    } else {
        Err(AppError::NotFound)
    }
}

async fn users_view(
    db: &Db,
    user: &CurrentUser,
    hx: Hx,
    note: Option<(&str, bool)>,
) -> AppResult<Response> {
    let users = admin::users(&mut *db.conn().await?).await?;
    let f = frame(db, user, hx, None, &[]).await?;
    Ok(v::users_page(f, &users, note).into_response())
}

async fn groups_view(
    db: &Db,
    user: &CurrentUser,
    hx: Hx,
    note: Option<(&str, bool)>,
) -> AppResult<Response> {
    let (groups, users) = {
        let mut c = db.conn().await?;
        let groups = admin::groups(&mut c).await?;
        let users: Vec<(Uuid, String)> = admin::users(&mut c)
            .await?
            .into_iter()
            .filter(|u| u.active)
            .map(|u| (u.id, u.name))
            .collect();
        (groups, users)
    };
    let f = frame(db, user, hx, None, &[]).await?;
    Ok(v::groups_page(f, &groups, &users, note).into_response())
}

pub async fn users(db: Db, user: CurrentUser, hx: Hx) -> AppResult<Response> {
    master(&user)?;
    users_view(&db, &user, hx, None).await
}

pub async fn groups(db: Db, user: CurrentUser, hx: Hx) -> AppResult<Response> {
    master(&user)?;
    groups_view(&db, &user, hx, None).await
}

/// Hashes a password while the request holds no transaction and no connection: hashing is
/// slow and is not database work.
async fn hash_outside_transaction(
    st: &AppState,
    db: &Db,
    user: &CurrentUser,
    password: String,
) -> AppResult<String> {
    db.pause().await?;
    let hash = password::hash_async(password).await;
    db.resume(&st.pool, user.id).await?;
    hash.map_err(AppError::Internal)
}

#[derive(Deserialize)]
pub struct NewUser {
    #[serde(default)]
    name: String,
    #[serde(default)]
    password: String,
}

pub async fn create_user(
    State(st): State<AppState>,
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Form(f): Form<NewUser>,
) -> AppResult<Response> {
    master(&user)?;
    if f.password.chars().count() < 10 {
        return users_view(
            &db,
            &user,
            hx,
            Some(("The password must have at least 10 characters.", true)),
        )
        .await;
    }
    // Hash first, with no transaction open; then create the user and set the password
    // together.
    let hash = hash_outside_transaction(&st, &db, &user, f.password).await?;
    let created = admin::create_principal(&mut *db.conn().await?, "user", &f.name).await;
    let id = match created {
        Ok(id) => id,
        Err(AppError::Rule(m)) => return users_view(&db, &user, hx, Some((&m, true))).await,
        Err(e) => return Err(e),
    };
    admin::set_password(&mut *db.conn().await?, id, &hash).await?;
    let msg = format!("Created user “{}”.", f.name.trim());
    users_view(&db, &user, hx, Some((&msg, false))).await
}

#[derive(Deserialize)]
pub struct ResetForm {
    user: Uuid,
    #[serde(default)]
    password: String,
}

pub async fn reset_password(
    State(st): State<AppState>,
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Form(f): Form<ResetForm>,
) -> AppResult<Response> {
    master(&user)?;
    if f.password.chars().count() < 10 {
        return users_view(
            &db,
            &user,
            hx,
            Some(("The password must have at least 10 characters.", true)),
        )
        .await;
    }
    let hash = hash_outside_transaction(&st, &db, &user, f.password).await?;
    // The master's own session stays when they reset their own password.
    let keep = (f.user == user.id).then_some(user.token.as_str());
    let ended = admin::reset_password(&mut *db.conn().await?, f.user, &hash, keep).await?;
    let page = users_view(
        &db,
        &user,
        hx,
        Some((
            "Password changed. The user is signed out everywhere.",
            false,
        )),
    )
    .await?;
    Ok(crate::auth::middleware::EndedSessions(ended).attach(page))
}

#[derive(Deserialize)]
pub struct UserForm {
    user: Uuid,
}

pub async fn deactivate(
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Form(f): Form<UserForm>,
) -> AppResult<Response> {
    master(&user)?;
    let ended = admin::deactivate(&mut *db.conn().await?, f.user).await?;
    let page = users_view(
        &db,
        &user,
        hx,
        Some(("User deactivated and signed out everywhere.", false)),
    )
    .await?;
    Ok(crate::auth::middleware::EndedSessions(ended).attach(page))
}

#[derive(Deserialize)]
pub struct NewGroup {
    #[serde(default)]
    name: String,
}

pub async fn create_group(
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Form(f): Form<NewGroup>,
) -> AppResult<Response> {
    master(&user)?;
    let r = admin::create_principal(&mut *db.conn().await?, "group", &f.name).await;
    match r {
        Ok(_) => {
            let msg = format!("Created group “{}”.", f.name.trim());
            groups_view(&db, &user, hx, Some((&msg, false))).await
        }
        Err(AppError::Rule(m)) => groups_view(&db, &user, hx, Some((&m, true))).await,
        Err(e) => Err(e),
    }
}

#[derive(Deserialize)]
pub struct MemberForm {
    group: Uuid,
    member: Uuid,
    add: String,
}

pub async fn set_member(
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Form(f): Form<MemberForm>,
) -> AppResult<Response> {
    master(&user)?;
    admin::set_member(&mut *db.conn().await?, f.group, f.member, f.add == "true").await?;
    groups_view(&db, &user, hx, None).await
}
