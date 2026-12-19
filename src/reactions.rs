use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
};
use axum_extra::extract::Multipart;

use crate::{
    AppError, AppState, auth::current_user, db, db_call, html, upload::save_reaction_emoji,
};

pub async fn catalog(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    if current_user(&state, &headers).await?.is_none() {
        return Err(AppError::unauthorized());
    }
    let emojis = db_call(&state, db::load_emojis).await?;
    let json = serde_json::to_string(&emojis).map_err(|error| {
        eprintln!("could not serialize emoji catalog: {error}");
        AppError::internal("could not serialize emoji catalog")
    })?;
    let hash = json.bytes().fold(0xcbf29ce484222325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
    });
    let etag = format!("\"{hash:016x}\"");
    let not_modified = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value.split(',').any(|tag| {
                let tag = tag.trim();
                tag == "*" || tag.strip_prefix("W/").unwrap_or(tag) == etag
            })
        });
    let response_headers = [
        (
            header::CONTENT_TYPE,
            "application/json; charset=utf-8".to_owned(),
        ),
        (header::CACHE_CONTROL, "private, no-cache".to_owned()),
        (header::ETAG, etag),
    ];
    Ok(if not_modified {
        (StatusCode::NOT_MODIFIED, response_headers, "").into_response()
    } else {
        (StatusCode::OK, response_headers, json).into_response()
    })
}

pub async fn page(State(state): State<AppState>, headers: HeaderMap) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let emojis = db_call(&state, db::load_custom_emojis).await?;
    let leaderboard = db_call(&state, db::load_reaction_leaderboard).await?;
    Ok(Html(html::render_reactions(&user, &emojis, &leaderboard)).into_response())
}

pub async fn upload(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Result<Response, AppError> {
    let Some(_) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let mut name = None;
    let mut bytes = None;
    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| AppError::bad_request("invalid form"))?
    {
        let field_name = field.name().unwrap_or_default().to_owned();
        if field_name == "name" {
            name = Some(
                field
                    .text()
                    .await
                    .map_err(|_| AppError::bad_request("invalid name"))?,
            );
        } else if field_name == "file" {
            bytes = Some(
                field
                    .bytes()
                    .await
                    .map_err(|_| AppError::bad_request("invalid file"))?
                    .to_vec(),
            );
        }
    }
    let name = name.unwrap_or_default();
    let name = name.trim();
    if name.is_empty()
        || name.len() > 100
        || !name
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
    {
        return Err(AppError::bad_request("invalid emoji name"));
    }
    let bytes = bytes.ok_or_else(|| AppError::bad_request("missing emoji file"))?;
    let upload_dir = state.upload_dir.clone();
    let name_owned = name.to_owned();
    let filename =
        tokio::task::spawn_blocking(move || save_reaction_emoji(&upload_dir, &name_owned, &bytes))
            .await
            .map_err(AppError::task)?
            .map_err(|_| AppError::bad_request("invalid emoji image"))?;
    let name_owned = name.to_owned();
    db_call(&state, move |db| {
        db::create_custom_emoji(db, &name_owned, &filename)
    })
    .await?;
    Ok(Redirect::to("/reactions").into_response())
}

pub async fn delete(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(emoji_id): Path<i64>,
) -> Result<Response, AppError> {
    let Some(_) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let filename = db_call(&state, move |db| db::delete_custom_emoji(db, emoji_id)).await?;
    if let Some(filename) = filename {
        let path = state.upload_dir.join("reactions").join(filename);
        let _ = tokio::fs::remove_file(path).await;
    }
    Ok(Redirect::to("/reactions").into_response())
}
