use std::{convert::Infallible, time::Duration};

use axum::{
    Form,
    extract::{Path, Query, State},
    http::{HeaderMap, StatusCode},
    response::{
        Html, IntoResponse, Redirect, Response, Sse,
        sse::{Event, KeepAlive},
    },
};
use axum_extra::extract::Multipart;
use serde::Deserialize;
use tokio_stream::{StreamExt, wrappers::BroadcastStream};

use crate::{
    AppError, AppState, LiveMessage,
    auth::current_user,
    db, db_call, html,
    upload::{IncomingUpload, delete_uploads, save_uploads},
};

#[derive(Deserialize)]
pub struct ThreadForm {
    name: String,
    parent: Option<i64>,
}

#[derive(Deserialize)]
pub struct RenameThreadForm {
    name: String,
}

#[derive(Deserialize)]
pub struct TargetQuery {
    message: Option<i64>,
    date: Option<String>,
    latest: Option<String>,
}

#[derive(Deserialize)]
pub struct PageQuery {
    before: Option<i64>,
    after: Option<i64>,
}

#[derive(Deserialize)]
pub struct ThreadQuery {
    thread_id: i64,
}

#[derive(Deserialize)]
pub struct EmojiForm {
    emoji_id: i64,
}

#[derive(Deserialize)]
pub struct EditForm {
    message: String,
}

pub fn broadcast_system_message(state: &AppState, message_id: i64) {
    let _ = state.messages.send(LiveMessage {
        thread_id: 1,
        event: "system-message".into(),
        data: message_id.to_string(),
    });
    let _ = state.thread_updates.send(crate::ThreadUpdate::Activity {
        thread_id: 1,
        author_id: 1,
    });
}

async fn parse_message_multipart(
    state: &AppState,
    mut multipart: Multipart,
) -> Result<(String, Vec<IncomingUpload>), AppError> {
    let mut message = None;
    let mut uploads = Vec::new();
    let mut total_bytes = 0usize;

    while let Some(field) = multipart
        .next_field()
        .await
        .map_err(|_| AppError::bad_request("invalid form"))?
    {
        let field_name = field.name().unwrap_or_default().to_owned();
        if field_name == "message" {
            message = Some(
                field
                    .text()
                    .await
                    .map_err(|_| AppError::bad_request("invalid message"))?,
            );
        } else if field_name == "files" {
            let original_name = field.file_name().unwrap_or("upload").to_owned();
            let content_type = field
                .content_type()
                .unwrap_or("application/octet-stream")
                .to_owned();
            let bytes = field
                .bytes()
                .await
                .map_err(|_| AppError::bad_request("invalid upload"))?
                .to_vec();
            total_bytes = total_bytes.saturating_add(bytes.len());
            if total_bytes > state.max_upload_bytes {
                return Err(AppError::bad_request("upload is too large"));
            }
            if !bytes.is_empty() {
                uploads.push(IncomingUpload {
                    bytes,
                    original_name,
                    content_type,
                });
            }
        }
    }

    let message = message.unwrap_or_default();
    let message = message.trim();
    if (message.is_empty() && uploads.is_empty()) || message.len() > 4096 {
        return Err(AppError::bad_request("invalid message"));
    }
    Ok((message.to_owned(), uploads))
}

pub async fn thread_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(thread_id): Path<i64>,
    Query(query): Query<TargetQuery>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let thread = db_call(&state, move |db| db::find_thread(db, thread_id)).await?;
    let Some(mut thread) = thread else {
        return Err(AppError::not_found());
    };
    let query_message = if query.latest.is_some() {
        None
    } else if let Some(date) = query.date.as_deref() {
        let date = date.to_owned();
        db_call(&state, move |db| {
            db::find_message_on_date(db, thread_id, &date)
        })
        .await?
    } else {
        query.message
    };
    let messages = db_call(&state, move |db| {
        db::load_messages(db, user.id, thread_id, query_message, 50)
    })
    .await?;
    let last_read = db_call(&state, move |db| {
        db::last_seen_message_id(db, user.id, thread_id)
    })
    .await?;
    let custom_emojis = db_call(&state, db::load_custom_emojis).await?;
    let users = db_call(&state, db::load_users).await?;
    if let Some(latest) = messages.last() {
        let latest_id = latest.id;
        db_call(&state, move |db| {
            db::mark_seen(db, user.id, thread_id, latest_id)
        })
        .await?;
    }
    let threads = db_call(&state, move |db| db::load_threads(db, user.id)).await?;
    thread.muted = threads
        .iter()
        .find(|item| item.id == thread_id)
        .is_some_and(|item| item.muted);

    let rendered = if headers.get("hx-request").is_some() {
        html::render_chat_layout(
            &user,
            &thread,
            &threads,
            &messages,
            query_message,
            &custom_emojis,
            &users,
            last_read,
        )
    } else {
        html::render_chat(
            &user,
            &thread,
            &threads,
            &messages,
            query_message,
            &custom_emojis,
            &users,
            last_read,
        )
    };
    Ok(Html(rendered).into_response())
}

pub async fn create_thread(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<ThreadForm>,
) -> Result<Response, AppError> {
    let Some(_) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let name = form.name.trim();
    if name.is_empty() || name.len() > 100 {
        return Err(AppError::bad_request("invalid thread name"));
    }
    if let Some(parent_id) = form.parent {
        let parent = db_call(&state, move |db| db::find_thread(db, parent_id)).await?;
        if parent.is_none() {
            return Err(AppError::bad_request("invalid parent thread"));
        }
    }
    let name = name.to_owned();
    let thread_id = db_call(&state, move |db| db::create_thread(db, &name, form.parent)).await?;
    let _ = state.thread_updates.send(crate::ThreadUpdate::Reload);
    Ok(Redirect::to(&format!("/threads/{thread_id}")).into_response())
}

pub async fn rename_thread(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(thread_id): Path<i64>,
    Form(form): Form<RenameThreadForm>,
) -> Result<Response, AppError> {
    let Some(_) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let name = form.name.trim();
    if name.is_empty() || name.len() > 100 {
        return Err(AppError::bad_request("invalid thread name"));
    }
    let name = name.to_owned();
    let renamed = db_call(&state, move |db| db::rename_thread(db, thread_id, &name)).await?;
    if !renamed {
        return Err(AppError::not_found());
    }
    let _ = state.thread_updates.send(crate::ThreadUpdate::Reload);
    Ok(Redirect::to(&format!("/threads/{thread_id}")).into_response())
}

pub async fn create_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(thread_id): Path<i64>,
    multipart: Multipart,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let thread = db_call(&state, move |db| db::find_thread(db, thread_id)).await?;
    if thread.is_none() {
        return Err(AppError::not_found());
    }

    let (content, uploads) = parse_message_multipart(&state, multipart).await?;
    let message_id = db_call(&state, move |db| {
        db::insert_message(db, thread_id, user.id, &content)
    })
    .await?;

    let upload_dir = state.upload_dir.clone();
    let attachments =
        match tokio::task::spawn_blocking(move || save_uploads(&upload_dir, message_id, &uploads))
            .await
        {
            Ok(Ok(attachments)) => attachments,
            Ok(Err(_)) | Err(_) => {
                let _ = db_call(&state, move |db| db::delete_message(db, message_id)).await;
                delete_uploads(&state.upload_dir, message_id);
                return Err(AppError::internal("could not save uploads"));
            }
        };

    if let Err(error) = db_call(&state, move |db| {
        db::update_message_attachments(db, message_id, &attachments)
    })
    .await
    {
        let _ = db_call(&state, move |db| db::delete_message(db, message_id)).await;
        delete_uploads(&state.upload_dir, message_id);
        return Err(error);
    }

    let message = db_call(&state, move |db| db::load_message(db, user.id, message_id)).await?;
    let Some(message) = message else {
        return Err(AppError::internal("message was not saved"));
    };
    let custom_emojis = db_call(&state, db::load_custom_emojis).await?;
    let fragment = html::live_message_html(&message, &user, &custom_emojis);
    let _ = state.messages.send(LiveMessage {
        thread_id,
        event: "message".into(),
        data: fragment,
    });
    let _ = state.thread_updates.send(crate::ThreadUpdate::Activity {
        thread_id,
        author_id: user.id,
    });
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub async fn older_messages(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(thread_id): Path<i64>,
    Query(query): Query<PageQuery>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let thread = db_call(&state, move |db| db::find_thread(db, thread_id)).await?;
    if thread.is_none() {
        return Err(AppError::not_found());
    }
    let messages = if let Some(before) = query.before {
        db_call(&state, move |db| {
            db::load_messages_before(db, user.id, thread_id, before, 50)
        })
        .await?
    } else if let Some(after) = query.after {
        db_call(&state, move |db| {
            db::load_messages_after(db, user.id, thread_id, after, 50)
        })
        .await?
    } else {
        return Err(AppError::bad_request("message cursor required"));
    };
    let custom_emojis = db_call(&state, db::load_custom_emojis).await?;
    let html = if query.before.is_some() {
        html::render_older(thread_id, &messages, &user, &custom_emojis)
    } else {
        html::render_newer(thread_id, &messages, &user, &custom_emojis)
    };
    Ok(Html(html).into_response())
}

pub async fn edit_page(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(message_id): Path<i64>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let message = db_call(&state, move |db| db::load_message(db, user.id, message_id)).await?;
    let Some(message) = message else {
        return Err(AppError::not_found());
    };
    if message.author_id != Some(user.id) {
        return Err(AppError::unauthorized());
    }
    let thread_id = db_call(&state, move |db| db::message_thread_id(db, message_id))
        .await?
        .ok_or_else(AppError::not_found)?;
    if headers.contains_key("hx-request") {
        Ok(Html(html::render_edit_fragment(&user, &message)).into_response())
    } else {
        Ok(Html(html::render_edit(&user, thread_id, &message)).into_response())
    }
}

pub async fn edit_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(message_id): Path<i64>,
    Form(form): Form<EditForm>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let content = form.message.trim();
    if content.is_empty() || content.len() > 4096 {
        return Err(AppError::bad_request("invalid message"));
    }
    let message = db_call(&state, move |db| db::load_message(db, user.id, message_id)).await?;
    let Some(message) = message else {
        return Err(AppError::not_found());
    };
    if message.author_id != Some(user.id) {
        return Err(AppError::unauthorized());
    }
    let thread_id = db_call(&state, move |db| db::message_thread_id(db, message_id))
        .await?
        .ok_or_else(AppError::not_found)?;
    let content = content.to_owned();
    db_call(&state, move |db| {
        db::update_message(db, message_id, &content)
    })
    .await?;
    let message = db_call(&state, move |db| db::load_message(db, user.id, message_id)).await?;
    let Some(message) = message else {
        return Err(AppError::internal("message was not saved"));
    };
    let custom_emojis = db_call(&state, db::load_custom_emojis).await?;
    let fragment = html::message_html(&message, &user, &custom_emojis, false);
    let _ = state.messages.send(LiveMessage {
        thread_id,
        event: format!("replace-message-{message_id}"),
        data: fragment,
    });
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub async fn delete_message(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(message_id): Path<i64>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let thread_id = db_call(&state, move |db| db::message_thread_id(db, message_id))
        .await?
        .ok_or_else(AppError::not_found)?;
    let admin = user.role == "admin";
    let deleted = db_call(&state, move |db| {
        db::delete_message_for_user(db, message_id, user.id, admin)
    })
    .await?;
    if !deleted {
        return Err(AppError::unauthorized());
    }
    Ok(Redirect::to(&format!("/threads/{thread_id}")).into_response())
}

pub async fn undo(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path((kind, id)): Path<(String, i64)>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    match kind.as_str() {
        "message" => {
            let restored = db_call(&state, move |db| db::restore_message(db, id)).await?;
            if !restored {
                return Err(AppError::not_found());
            }
            let thread_id = db_call(&state, move |db| db::message_thread_id(db, id))
                .await?
                .ok_or_else(AppError::not_found)?;
            let thread_updates = state.clone();
            let _ = thread_updates
                .thread_updates
                .send(crate::ThreadUpdate::Activity {
                    thread_id,
                    author_id: user.id,
                });
        }
        "thread" => {
            let restored = db_call(&state, move |db| db::restore_thread(db, id)).await?;
            if !restored {
                return Err(AppError::not_found());
            }
            let _ = state.thread_updates.send(crate::ThreadUpdate::Reload);
        }
        "user" if user.role == "admin" => {
            let restored = db_call(&state, move |db| db::restore_user(db, id)).await?;
            if !restored {
                return Err(AppError::not_found());
            }
        }
        _ => return Err(AppError::bad_request("invalid undo type")),
    }
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub async fn react(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(message_id): Path<i64>,
    Form(form): Form<EmojiForm>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let thread_id = db_call(&state, move |db| db::message_thread_id(db, message_id))
        .await?
        .ok_or_else(AppError::not_found)?;
    db_call(&state, move |db| {
        db::toggle_reaction(db, message_id, user.id, form.emoji_id)
    })
    .await?;
    let message = db_call(&state, move |db| db::load_message(db, user.id, message_id)).await?;
    let Some(message) = message else {
        return Err(AppError::internal("message was not saved"));
    };
    let custom_emojis = db_call(&state, db::load_custom_emojis).await?;
    let fragment = html::message_html(&message, &user, &custom_emojis, false);
    let _ = state.messages.send(LiveMessage {
        thread_id,
        event: format!("replace-message-{message_id}"),
        data: fragment,
    });
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub async fn toggle_mute(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(thread_id): Path<i64>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    db_call(&state, move |db| db::toggle_mute(db, user.id, thread_id)).await?;
    Ok(Redirect::to(&format!("/threads/{thread_id}")).into_response())
}

pub async fn toggle_archive(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(thread_id): Path<i64>,
) -> Result<Response, AppError> {
    let Some(_) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    db_call(&state, move |db| db::toggle_archive(db, thread_id)).await?;
    let _ = state.thread_updates.send(crate::ThreadUpdate::Reload);
    Ok(Redirect::to(&format!("/threads/{thread_id}")).into_response())
}

#[derive(Deserialize)]
pub struct MarkAllReadForm {
    thread_id: i64,
}

pub async fn mark_all_read(
    State(state): State<AppState>,
    headers: HeaderMap,
    Form(form): Form<MarkAllReadForm>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    db_call(&state, move |db| db::mark_all_seen(db, user.id)).await?;
    if headers.get("hx-request").is_some() {
        let threads = db_call(&state, move |db| db::load_threads(db, user.id)).await?;
        Ok(Html(html::render_thread_list(&threads, form.thread_id)).into_response())
    } else {
        Ok(Redirect::to(&format!("/threads/{}", form.thread_id)).into_response())
    }
}

#[derive(Deserialize)]
pub struct ArchivedQuery {
    offset: i64,
}

pub async fn archived_threads(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ArchivedQuery>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let threads = db_call(&state, move |db| {
        db::load_archived_threads(db, user.id, query.offset, 5)
    })
    .await?;
    Ok(Html(html::render_archived_fragment(
        &threads,
        query.offset + threads.len() as i64,
        threads.len() == 5,
    ))
    .into_response())
}

pub async fn events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ThreadQuery>,
) -> Result<Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>>, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Err(AppError::unauthorized());
    };
    let thread_id = query.thread_id;
    let message_receiver = state.messages.subscribe();
    let message_state = state.clone();
    let message_user = user.clone();
    let message_stream = BroadcastStream::new(message_receiver)
        .then(move |result| {
            let state = message_state.clone();
            let user = message_user.clone();
            async move {
                let message = result.ok()?;
                if message.thread_id != thread_id {
                    return None;
                }
                if message.event == "system-message" {
                    let id = message.data.parse::<i64>().ok()?;
                    let result = db_call(&state, move |db| {
                        Ok((
                            db::load_message(db, user.id, id)?,
                            db::load_custom_emojis(db)?,
                        ))
                    })
                    .await;
                    return match result {
                        Ok((Some(message), emojis)) => Some(Ok(Event::default()
                            .event("message")
                            .data(html::live_message_html(&message, &user, &emojis)))),
                        Ok((None, _)) => None,
                        Err(_) => {
                            eprintln!("could not render system message {id}");
                            None
                        }
                    };
                }
                Some(Ok::<Event, Infallible>(
                    Event::default().event(message.event).data(message.data),
                ))
            }
        })
        .filter_map(|event| event);

    let thread_receiver = state.thread_updates.subscribe();
    let state_for_thread_stream = state.clone();
    let thread_stream = BroadcastStream::new(thread_receiver)
        .then(move |update| {
            let state = state_for_thread_stream.clone();
            async move {
                match update.ok()? {
                    crate::ThreadUpdate::Reload => {
                        let threads = db_call(&state, move |db| db::load_threads(db, user.id))
                            .await
                            .ok()?;
                        Some(Ok::<Event, Infallible>(
                            Event::default()
                                .event("thread-list")
                                .data(html::render_thread_list(&threads, thread_id)),
                        ))
                    }
                    crate::ThreadUpdate::Activity {
                        thread_id: updated_thread,
                        author_id,
                    } => {
                        if updated_thread == thread_id || author_id == user.id {
                            return None;
                        }
                        let thread = match db_call(&state, move |db| {
                            db::load_thread_activity(db, user.id, updated_thread)
                        })
                        .await
                        {
                            Ok(thread) => thread?,
                            Err(error) => {
                                eprintln!("could not load thread activity: {}", error.message);
                                return None;
                            }
                        };
                        Some(Ok::<Event, Infallible>(
                            Event::default().event("thread-activity").data(
                                serde_json::json!({
                                    "threadId": updated_thread,
                                    "authorId": author_id,
                                    "unread": thread.unread,
                                    "unreadCount": thread.unread_count,
                                    "muted": thread.muted,
                                    "tagged": thread.tagged
                                })
                                .to_string(),
                            ),
                        ))
                    }
                }
            }
        })
        .filter_map(|event| event);

    let stream = message_stream.merge(thread_stream);
    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    ))
}
