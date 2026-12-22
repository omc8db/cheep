use argon2::{Argon2, PasswordHash, PasswordHasher, PasswordVerifier};
use axum::{
    Form,
    extract::{Path, Query, State},
    http::{HeaderMap, HeaderValue, StatusCode, Uri, header},
    response::{Html, IntoResponse, Redirect, Response},
};
use axum_extra::extract::Multipart;
use qrcode::{QrCode, render::svg};
use serde::Deserialize;
use std::time::{Duration, Instant};

use crate::{AppError, AppState, LoginAttempts, chat, db, db_call, db_write, html, upload};

#[derive(Deserialize)]
pub struct LoginForm {
    #[serde(alias = "email")]
    login: String,
    password: String,
}

#[derive(Deserialize)]
pub struct RegisterForm {
    name: String,
    username: String,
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

pub fn hash_password(password: &str) -> Result<String, AppError> {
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

fn reserve_login(attempts: &mut LoginAttempts, email: &str, now: Instant, token: u128) -> bool {
    attempts.retain(|_, entries| {
        entries.retain(|(time, _)| now.duration_since(*time) < Duration::from_secs(300));
        !entries.is_empty()
    });
    if attempts
        .get(email)
        .is_some_and(|entries| entries.len() >= 5)
        || (!attempts.contains_key(email) && attempts.len() >= 10_000)
    {
        return false;
    }
    attempts
        .entry(email.to_owned())
        .or_default()
        .push_back((now, token));
    true
}

fn release_login(attempts: &mut LoginAttempts, email: &str, token: u128) {
    if let Some(entries) = attempts.get_mut(email) {
        entries.retain(|(_, id)| *id != token);
        if entries.is_empty() {
            attempts.remove(email);
        }
    }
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
    match current_user(&state, &headers).await? {
        Some(_) => Ok(Redirect::to("/threads/1").into_response()),
        None => Ok(Html(html::render_landing()).into_response()),
    }
}

pub async fn login_page(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    if current_user(&state, &headers).await?.is_some() {
        Ok(Redirect::to("/").into_response())
    } else {
        Ok(Html(html::render_login(None)).into_response())
    }
}

pub async fn invite_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(code): Path<String>,
) -> Result<Response, AppError> {
    if current_user(&state, &headers).await?.is_some() {
        return Ok(Redirect::to("/").into_response());
    }
    let lookup_code = code.clone();
    let invite = db_call(&state, move |db| db::find_active_invite(db, &lookup_code)).await?;
    Ok(match invite {
        Some(invite) => {
            Html(html::render_register(&invite, &state.server_name, None)).into_response()
        }
        None => (StatusCode::GONE, Html(html::render_invalid_invite())).into_response(),
    })
}

pub async fn login(
    State(state): State<AppState>,
    Form(form): Form<LoginForm>,
) -> Result<Response, AppError> {
    let login = form.login.trim().to_lowercase();
    if login.is_empty() || login.len() > 254 {
        return Err(AppError::bad_request("invalid login"));
    }
    let token = rand::random::<u128>();
    {
        let mut attempts = state
            .login_attempts
            .lock()
            .map_err(|_| AppError::internal("login limiter lock poisoned"))?;
        if !reserve_login(&mut attempts, &login, Instant::now(), token) {
            return Ok((
                StatusCode::TOO_MANY_REQUESTS,
                Html(html::render_login(Some(
                    "Too many login attempts. Try again later.",
                ))),
            )
                .into_response());
        }
    }
    let lookup_login = login.clone();
    let user = db_call(&state, move |db| db::find_user_by_login(db, &lookup_login)).await?;
    let hash = user
        .as_ref()
        .map(|u| u.password_hash.clone())
        .unwrap_or_else(|| state.dummy_password_hash.clone());
    let valid = tokio::task::spawn_blocking(move || verify_password(&form.password, &hash))
        .await
        .map_err(AppError::task)?;
    if !valid || user.is_none() {
        return Ok((
            StatusCode::UNAUTHORIZED,
            Html(html::render_login(Some(
                "Invalid username, email, or password",
            ))),
        )
            .into_response());
    }

    let user = user.expect("verified user exists");
    {
        let mut attempts = state
            .login_attempts
            .lock()
            .map_err(|_| AppError::internal("login limiter lock poisoned"))?;
        release_login(&mut attempts, &login, token);
    }

    let id = random_session_id();
    let session_id = id.clone();
    db_write(&state, move |db| {
        db::create_session(db, user.id, &session_id)
    })
    .await?;
    redirect_with_cookie(&state, "/threads/1", Some(&id))
}

pub async fn register_from_invite(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(code): Path<String>,
    Form(form): Form<RegisterForm>,
) -> Result<Response, AppError> {
    if current_user(&state, &headers).await?.is_some() {
        return Ok(Redirect::to("/").into_response());
    }
    let lookup_code = code.clone();
    let Some(invite) = db_call(&state, move |db| db::find_active_invite(db, &lookup_code)).await?
    else {
        return Ok((StatusCode::GONE, Html(html::render_invalid_invite())).into_response());
    };
    let name = form.name.trim().to_owned();
    let username = form.username.trim().to_lowercase();
    let email = form.email.trim().to_lowercase();
    if name.is_empty()
        || name.len() > 100
        || username.is_empty()
        || username.len() > 32
        || !username
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
        || !email.contains('@')
        || email.len() > 254
        || form.password.len() < 8
        || form.password.len() > 128
        || form.password != form.password_confirm
    {
        return Ok((
            StatusCode::BAD_REQUEST,
            Html(html::render_register(
                &invite,
                &state.server_name,
                Some("Invalid registration details"),
            )),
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
            Html(html::render_register(
                &invite,
                &state.server_name,
                Some("That email is already registered"),
            )),
        )
            .into_response());
    }
    let username_owned = username.clone();
    let username_exists = db_call(&state, move |db| {
        db::username_taken(db, &username_owned, None)
    })
    .await?;
    if username_exists {
        return Ok((
            StatusCode::CONFLICT,
            Html(html::render_register(
                &invite,
                &state.server_name,
                Some("That username is already taken"),
            )),
        )
            .into_response());
    }

    let (user_id, message_id) = db_write(&state, move |db| {
        db::register_from_invite(db, &code, &name, &username, &email, &password_hash)
    })
    .await?
    .ok_or_else(|| AppError::bad_request("invite is no longer valid"))?;
    chat::broadcast_system_message(&state, message_id);
    let id = random_session_id();
    let session_id = id.clone();
    db_write(&state, move |db| {
        db::create_session(db, user_id, &session_id)
    })
    .await?;
    redirect_with_cookie(&state, "/", Some(&id))
}

pub async fn new_invite(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    Ok(Html(html::render_invite_page(&user)).into_response())
}

pub async fn create_invite(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let code = db_write(&state, move |db| db::create_invite(db, user.id)).await?;
    Ok(Html(html::render_invite_created(&user, &code)).into_response())
}

#[derive(Deserialize)]
pub struct InviteQrQuery {
    base: String,
}

pub async fn invite_qr(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(code): Path<String>,
    Query(query): Query<InviteQrQuery>,
) -> Result<Response, AppError> {
    if current_user(&state, &headers).await?.is_none() {
        return Err(AppError::unauthorized());
    }
    if code.len() != 32 || !code.chars().all(|character| character.is_ascii_hexdigit()) {
        return Err(AppError::bad_request("invalid invite"));
    }
    let uri: Uri = query
        .base
        .parse()
        .map_err(|_| AppError::bad_request("invalid invite base URL"))?;
    if !matches!(uri.scheme_str(), Some("http" | "https"))
        || uri.host().is_none()
        || !matches!(uri.path(), "" | "/")
        || uri.query().is_some()
    {
        return Err(AppError::bad_request("invalid invite base URL"));
    }
    let url = format!("{}/invite/{code}", query.base.trim_end_matches('/'));
    let qr =
        QrCode::new(url.as_bytes()).map_err(|_| AppError::internal("could not create QR code"))?;
    let svg = qr
        .render::<svg::Color>()
        .min_dimensions(240, 240)
        .dark_color(svg::Color("#0f172a"))
        .light_color(svg::Color("#ffffff"))
        .build();
    Ok((
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "no-store"),
        ],
        svg,
    )
        .into_response())
}

pub async fn logout(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    if let Some(id) = session_id(&headers) {
        db_write(&state, move |db| db::delete_session(db, &id)).await?;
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
    let mut username = None;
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
        } else if field_name == "username" {
            username = Some(
                field
                    .text()
                    .await
                    .map_err(|_| AppError::bad_request("invalid username"))?,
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
    let username = username.unwrap_or_default().trim().to_lowercase();
    if name.is_empty()
        || name.len() > 100
        || username.is_empty()
        || username.len() > 32
        || !username
            .chars()
            .all(|character| character.is_ascii_alphanumeric() || character == '_')
    {
        return Ok((
            StatusCode::BAD_REQUEST,
            Html(html::render_settings(&user, Some("Invalid name"))),
        )
            .into_response());
    }
    let username_owned = username.clone();
    let current_id = user.id;
    let username_exists = db_call(&state, move |db| {
        db::username_taken(db, &username_owned, Some(current_id))
    })
    .await?;
    if username_exists {
        return Ok((
            StatusCode::BAD_REQUEST,
            Html(html::render_settings(
                &user,
                Some("That username is already taken"),
            )),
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
    db_write(&state, move |db| {
        db::update_user_profile(db, user.id, &name_owned, &username, picture_path.as_deref())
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
    db_write(&state, move |db| {
        db::update_user_password(db, user.id, &password_hash)
    })
    .await?;
    Ok(Redirect::to("/settings").into_response())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn login_limit_expires_and_success_does_not_clear_other_attempts() {
        let mut attempts = LoginAttempts::new();
        let start = Instant::now();
        for token in 0..5 {
            assert!(reserve_login(&mut attempts, "user", start, token));
        }
        assert!(reserve_login(&mut attempts, "other", start, 7));
        assert!(!reserve_login(
            &mut attempts,
            "user",
            start + Duration::from_secs(299),
            6
        ));
        release_login(&mut attempts, "user", 0);
        assert!(reserve_login(
            &mut attempts,
            "user",
            start + Duration::from_secs(299),
            8
        ));
        assert!(!reserve_login(
            &mut attempts,
            "user",
            start + Duration::from_secs(299),
            9
        ));
        assert!(reserve_login(
            &mut attempts,
            "user",
            start + Duration::from_secs(300),
            10
        ));
        assert_eq!(attempts["user"].len(), 2);
    }
}
