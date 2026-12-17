use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use axum::{
    Form,
    extract::State,
    http::{HeaderMap, HeaderValue, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
};
use axum_extra::extract::Multipart;
use serde::Deserialize;

use crate::{AppError, AppState, db, db_call, html, upload};

#[derive(Deserialize)]
pub struct LoginForm {
    email: String,
    password: String,
}

#[derive(Deserialize)]
pub struct RegisterForm {
    name: String,
    email: String,
    password: String,
    password_confirm: String,
}

#[derive(Deserialize)]
pub struct PasswordForm {
    current_password: String,
    new_password: String,
    password_confirm: String,
}

fn session_id(headers: &HeaderMap) -> Option<String> {
    headers
        .get(header::COOKIE)?
        .to_str()
        .ok()?
        .split(';')
        .map(str::trim)
        .find_map(|cookie| cookie.strip_prefix("cheep_session="))
        .map(str::to_owned)
}

fn random_session_id() -> String {
    format!("{:032x}", rand::random::<u128>())
}

fn hash_password(password: &str) -> Result<String, AppError> {
    Argon2::default()
        .hash_password(password.as_bytes())
        .map(|hash| hash.to_string())
        .map_err(|_| AppError::internal("could not hash password"))
}

fn verify_password(password: &str, hash: &str) -> bool {
    let Ok(parsed) = PasswordHash::new(hash) else {
        return false;
    };
    Argon2::default()
        .verify_password(password.as_bytes(), &parsed)
        .is_ok()
}

fn cookie_header(state: &AppState, value: &str, clear: bool) -> String {
    let mut cookie = format!(
        "cheep_session={value}; HttpOnly; SameSite=Lax; Path=/; Max-Age={}",
        if clear { 0 } else { 2_592_000 }
    );
    if state.secure_cookies {
        cookie.push_str("; Secure");
    }
    cookie
}

fn redirect_with_cookie(
    state: &AppState,
    location: &str,
    session_id: Option<&str>,
) -> Result<Response, AppError> {
    let mut response = Redirect::to(location).into_response();
    let cookie = match session_id {
        Some(id) => cookie_header(state, id, false),
        None => cookie_header(state, "", true),
    };
    let value = HeaderValue::from_str(&cookie)
        .map_err(|_| AppError::internal("could not create session cookie"))?;
    response.headers_mut().insert(header::SET_COOKIE, value);
    Ok(response)
}

pub async fn current_user(
    state: &AppState,
    headers: &HeaderMap,
) -> Result<Option<db::User>, AppError> {
    let Some(id) = session_id(headers) else {
        return Ok(None);
    };
    db_call(state, move |db| db::find_user_by_session(db, &id)).await
}

pub async fn index(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    if current_user(&state, &headers).await?.is_some() {
        Ok(Redirect::to("/threads/1").into_response())
    } else {
        Ok(Html(html::render_landing()).into_response())
    }
}

pub async fn login_page(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    if current_user(&state, &headers).await?.is_some() {
        Ok(Redirect::to("/threads/1").into_response())
    } else {
        Ok(Html(html::render_login(None)).into_response())
    }
}

pub async fn register_page(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    if current_user(&state, &headers).await?.is_some() {
        Ok(Redirect::to("/threads/1").into_response())
    } else {
        Ok(Html(html::render_register(None)).into_response())
    }
}

pub async fn login(
    State(state): State<AppState>,
    Form(form): Form<LoginForm>,
) -> Result<Response, AppError> {
    let email = form.email.trim().to_lowercase();
    let user = db_call(&state, move |db| db::find_user_by_email(db, &email)).await?;
    let Some(user) = user else {
        return Ok((
            StatusCode::UNAUTHORIZED,
            Html(html::render_login(Some("Invalid email or password"))),
        )
            .into_response());
    };
    if !verify_password(&form.password, &user.password_hash) {
        return Ok((
            StatusCode::UNAUTHORIZED,
            Html(html::render_login(Some("Invalid email or password"))),
        )
            .into_response());
    }

    let id = random_session_id();
    let session_id = id.clone();
    db_call(&state, move |db| {
        db::create_session(db, user.id, &session_id)
    })
    .await?;
    redirect_with_cookie(&state, "/threads/1", Some(&id))
}

pub async fn register(
    State(state): State<AppState>,
    Form(form): Form<RegisterForm>,
) -> Result<Response, AppError> {
    let name = form.name.trim().to_owned();
    let email = form.email.trim().to_lowercase();
    if name.is_empty()
        || name.len() > 100
        || !email.contains('@')
        || form.password.len() < 8
        || form.password.len() > 128
        || form.password != form.password_confirm
    {
        return Ok((
            StatusCode::BAD_REQUEST,
            Html(html::render_register(Some("Invalid registration details"))),
        )
            .into_response());
    }

    let password_hash = hash_password(&form.password)?;
    let existing = db_call(&state, {
        let email = email.clone();
        move |db| db::find_user_by_email(db, &email)
    })
    .await?;
    if existing.is_some() {
        return Ok((
            StatusCode::CONFLICT,
            Html(html::render_register(Some(
                "That email is already registered",
            ))),
        )
            .into_response());
    }

    let user_id = db_call(&state, move |db| {
        db::create_user(db, &name, &email, &password_hash)
    })
    .await?;
    let id = random_session_id();
    let session_id = id.clone();
    db_call(&state, move |db| {
        db::create_session(db, user_id, &session_id)
    })
    .await?;
    redirect_with_cookie(&state, "/threads/1", Some(&id))
}

pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    if let Some(id) = session_id(&headers) {
        db_call(&state, move |db| db::delete_session(db, &id)).await?;
    }
    redirect_with_cookie(&state, "/", None)
}

pub async fn settings(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    Ok(Html(html::render_settings(&user, None)).into_response())
}

pub async fn update_profile(
    State(state): State<AppState>,
    headers: HeaderMap,
    mut multipart: Multipart,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };

    let mut name = None;
    let mut picture = None;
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
        } else if field_name == "picture" {
            let bytes = field
                .bytes()
                .await
                .map_err(|_| AppError::bad_request("invalid picture"))?;
            if !bytes.is_empty() {
                picture = Some(bytes.to_vec());
            }
        }
    }

    let name = name.unwrap_or_default();
    let name = name.trim();
    if name.is_empty() || name.len() > 100 {
        return Ok((
            StatusCode::BAD_REQUEST,
            Html(html::render_settings(&user, Some("Invalid name"))),
        )
            .into_response());
    }

    let picture_path = if let Some(bytes) = picture {
        let upload_dir = state.upload_dir.clone();
        let user_id = user.id;
        Some(
            tokio::task::spawn_blocking(move || {
                upload::save_profile_picture(&upload_dir, user_id, &bytes)
            })
            .await
            .map_err(|_| AppError::internal("profile task failed"))?
            .map_err(|_| AppError::bad_request("invalid profile picture"))?,
        )
    } else {
        None
    };

    let name_owned = name.to_owned();
    db_call(&state, move |db| {
        db::update_user_profile(db, user.id, &name_owned, picture_path.as_deref())
    })
    .await?;
    Ok(Redirect::to("/settings").into_response())
}

pub async fn change_password(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<PasswordForm>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    if !verify_password(&form.current_password, &user.password_hash)
        || form.new_password.len() < 8
        || form.new_password.len() > 128
        || form.new_password != form.password_confirm
    {
        return Ok((
            StatusCode::BAD_REQUEST,
            Html(html::render_settings(
                &user,
                Some("Invalid password change"),
            )),
        )
            .into_response());
    }

    let password_hash = hash_password(&form.new_password)?;
    db_call(&state, move |db| {
        db::update_user_password(db, user.id, &password_hash)
    })
    .await?;
    Ok(Redirect::to("/settings").into_response())
}
