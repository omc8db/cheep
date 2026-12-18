use axum::{
    extract::{Path, State},
    http::HeaderMap,
    response::{Html, IntoResponse, Redirect, Response},
};

use crate::{AppError, AppState, auth::current_user, db, db_call, html};

pub async fn users(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    if user.role != "admin" {
        return Err(AppError::unauthorized());
    }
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
