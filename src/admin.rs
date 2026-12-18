use axum::{
    Form,
    extract::{Path, State},
    http::HeaderMap,
    response::{Html, IntoResponse, Redirect, Response},
};

use crate::{AppError, AppState, auth::current_user, chat, db, db_call, html};

#[derive(serde::Deserialize)]
pub struct RoleForm {
    role: String,
}

pub async fn users(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let users = db_call(&state, db::load_users).await?;
    Ok(Html(html::render_users(&user, &users)).into_response())
}

pub async fn kick(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(target_id): Path<i64>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    if user.role != "admin" {
        return Err(AppError::unauthorized());
    }

    let kicked = db_call(&state, move |db| db::kick_user(db, user.id, target_id)).await?;
    if !kicked {
        return Err(AppError::bad_request("could not kick user"));
    }

    Ok(Redirect::to("/users").into_response())
}

pub async fn set_role(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(target_id): Path<i64>,
    Form(form): Form<RoleForm>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    if user.role != "admin" {
        return Err(AppError::unauthorized());
    }
    let changed = db_call(&state, move |db| {
        db::set_user_role(db, user.id, target_id, &form.role)
    })
    .await?;
    let Some(message_id) = changed else {
        return Err(AppError::bad_request("could not set role"));
    };
    if let Some(message_id) = message_id {
        chat::broadcast_system_message(&state, message_id);
    }
    Ok(Redirect::to("/users").into_response())
}
