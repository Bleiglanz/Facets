//! Workflows: the master's list and editor, the default per kind of object, and the
//! overrides of a space (for its administrators). The SQL functions decide who may.

use super::{Hx, frame};
use crate::auth::CurrentUser;
use crate::db::{AppError, AppResult, Db};
use crate::model::{nodes, workflows};
use crate::views::workflows as v;
use axum::extract::{Path, Query};
use axum::response::{IntoResponse, Response};
use axum::{Form, Json};
use maud::Markup;
use serde::Deserialize;
use serde_json::{Value, json};
use uuid::Uuid;

fn master(user: &CurrentUser) -> AppResult<()> {
    if user.is_master {
        Ok(())
    } else {
        Err(AppError::NotFound)
    }
}

async fn list_view(
    db: &Db,
    user: &CurrentUser,
    hx: Hx,
    note: Option<(&str, bool)>,
) -> AppResult<Response> {
    let (flows, kinds) = {
        let mut c = db.conn().await?;
        (
            workflows::list(&mut c).await?,
            workflows::kinds(&mut c).await?,
        )
    };
    let f = frame(db, user, hx, None, &[]).await?;
    Ok(v::list_page(f, &flows, &kinds, note).into_response())
}

/// `GET /admin/workflows`
pub async fn page(db: Db, user: CurrentUser, hx: Hx) -> AppResult<Response> {
    master(&user)?;
    list_view(&db, &user, hx, None).await
}

/// `GET /admin/workflows/new`
pub async fn new(db: Db, user: CurrentUser, hx: Hx) -> AppResult<Response> {
    master(&user)?;
    let f = frame(&db, &user, hx, None, &[]).await?;
    Ok(v::editor_page(f, None, false).into_response())
}

#[derive(Deserialize, Default)]
pub struct Saved {
    saved: Option<String>,
}

/// `GET /admin/workflows/{id}`
pub async fn edit(
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Path(id): Path<i32>,
    Query(q): Query<Saved>,
) -> AppResult<Response> {
    master(&user)?;
    let flow = workflows::get(&mut *db.conn().await?, id)
        .await?
        .ok_or(AppError::NotFound)?;
    let f = frame(&db, &user, hx, None, &[]).await?;
    Ok(v::editor_page(f, Some(&flow), q.saved.is_some()).into_response())
}

/// `POST /ui/admin/workflows`: saves a definition; answers its id.
pub async fn save(db: Db, user: CurrentUser, Json(def): Json<Value>) -> AppResult<Json<Value>> {
    master(&user)?;
    if !def.is_object() {
        return Err(AppError::BadRequest(
            "a workflow definition is an object".into(),
        ));
    }
    // The function checks the rest; a category it does not know would fail as a constraint.
    let known = |s: &Value| matches!(s["category"].as_str(), Some("open" | "active" | "done"));
    if let Some(states) = def["states"].as_array()
        && !states.iter().all(known)
    {
        return Err(AppError::Rule(
            "the category of a state is open, active or done".into(),
        ));
    }
    let id = workflows::save(&mut *db.conn().await?, &def).await?;
    Ok(Json(json!({ "id": id })))
}

#[derive(Deserialize)]
pub struct Assign {
    facet: i32,
    /// Empty for "no workflow" (or, for a space, "inherit").
    #[serde(default)]
    workflow: String,
}

impl Assign {
    fn workflow(&self) -> AppResult<Option<i32>> {
        match self.workflow.trim() {
            "" => Ok(None),
            s => s
                .parse()
                .map(Some)
                .map_err(|_| AppError::BadRequest("invalid workflow".into())),
        }
    }
}

/// `POST /ui/admin/workflows/default`: the default workflow of a kind of object.
pub async fn set_default(
    db: Db,
    user: CurrentUser,
    hx: Hx,
    Form(f): Form<Assign>,
) -> AppResult<Response> {
    master(&user)?;
    workflows::set_default(&mut *db.conn().await?, f.facet, f.workflow()?).await?;
    list_view(
        &db,
        &user,
        hx,
        Some(("Saved. It applies to objects created from now on.", false)),
    )
    .await
}

async fn dialog_for(db: &Db, space: Uuid, saved: bool) -> AppResult<Markup> {
    let mut c = db.conn().await?;
    let node = nodes::get_live(&mut c, space, "space")
        .await?
        .ok_or(AppError::NotFound)?;
    if !node.can_admin() {
        return Err(AppError::Forbidden);
    }
    let overrides = workflows::overrides(&mut c, space).await?;
    let flows = workflows::list(&mut c).await?;
    Ok(v::space_dialog(
        space,
        &node.title,
        &overrides,
        &flows,
        saved,
    ))
}

/// `GET /ui/space-workflows/{id}`: "Workflows in this space".
pub async fn space_dialog(db: Db, Path(space): Path<Uuid>) -> AppResult<Markup> {
    dialog_for(&db, space, false).await
}

/// `POST /ui/space-workflows/{id}`: sets or removes one override; answers the dialog's body.
pub async fn set_override(
    db: Db,
    Path(space): Path<Uuid>,
    Form(f): Form<Assign>,
) -> AppResult<Markup> {
    workflows::set_override(&mut *db.conn().await?, space, f.facet, f.workflow()?).await?;
    dialog_for(&db, space, true).await
}
