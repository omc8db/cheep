use std::{convert::Infallible, time::Duration};

use axum::{
    Form,
    extract::{Path, Query, State},
    http::HeaderMap,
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
    parent: i64,
}

#[derive(Deserialize)]
pub struct TargetQuery {
    message: Option<i64>,
}

#[derive(Deserialize)]
pub struct BeforeQuery {
    before: i64,
}

#[derive(Deserialize)]
pub struct ThreadQuery {
    thread_id: i64,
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
    if message.is_empty() || message.len() > 4096 {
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
    let Some(thread) = thread else {
        return Err(AppError::not_found());
    };
    let threads = db_call(&state, db::load_threads).await?;
    let messages = db_call(&state, move |db| {
        db::load_messages(db, thread_id, query.message, 50)
    })
    .await?;

    Ok(Html(html::render_chat(
        &user,
        &thread,
        &threads,
        &messages,
        query.message,
    ))
    .into_response())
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
    let parent = db_call(&state, move |db| db::find_thread(db, form.parent)).await?;
    if parent.is_none() {
        return Err(AppError::bad_request("invalid parent thread"));
    }
    let name = name.to_owned();
    let thread_id = db_call(&state, move |db| {
        db::create_thread(db, &name, Some(form.parent))
    })
    .await?;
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

    let message = db_call(&state, move |db| db::load_message(db, message_id)).await?;
    let Some(message) = message else {
        return Err(AppError::internal("message was not saved"));
    };
    let fragment = html::message_html(&message);
    let _ = state.messages.send(LiveMessage {
        thread_id,
        fragment,
    });
    Ok(Redirect::to(&format!("/threads/{thread_id}")).into_response())
}

pub async fn older_messages(
    State(state): State<AppState>,
    headers: HeaderMap,
    Path(thread_id): Path<i64>,
    Query(query): Query<BeforeQuery>,
) -> Result<Response, AppError> {
    if current_user(&state, &headers).await?.is_none() {
        return Ok(Redirect::to("/").into_response());
    }
    let thread = db_call(&state, move |db| db::find_thread(db, thread_id)).await?;
    if thread.is_none() {
        return Err(AppError::not_found());
    }
    let messages = db_call(&state, move |db| {
        db::load_messages_before(db, thread_id, query.before, 50)
    })
    .await?;
    Ok(Html(html::render_older(thread_id, &messages)).into_response())
}

pub async fn events(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<ThreadQuery>,
) -> Result<Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>>, AppError> {
    if current_user(&state, &headers).await?.is_none() {
        return Err(AppError::unauthorized());
    }
    let receiver = state.messages.subscribe();
    let stream = BroadcastStream::new(receiver).filter_map(move |result| {
        result.ok().and_then(|message| {
            (message.thread_id == query.thread_id).then(|| {
                Ok::<Event, Infallible>(Event::default().event("message").data(message.fragment))
            })
        })
    });
    Ok(Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    ))
}
