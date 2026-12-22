use axum::{
    Json,
    extract::State,
    http::{HeaderMap, StatusCode, header},
    response::{IntoResponse, Response},
};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use sad_web_push::{
    ContentEncoding, SubscriptionInfo, VapidSignatureBuilder, WebPushClient, WebPushMessageBuilder,
};

use crate::{AppError, AppState, auth::current_user, db, db_call};

const SERVICE_WORKER: &str = r#"
self.addEventListener('install',event=>{
  self.skipWaiting();
});
self.addEventListener('activate',event=>{
  event.waitUntil(self.clients.claim());
});
self.addEventListener('push',event=>{
  let data={};
  try{data=event.data?.json()||{};}catch(error){console.warn('Invalid push payload',error);}
  event.waitUntil(self.registration.showNotification(data.title||'Cheep notification',{
    body:data.body||'New activity',
    icon:'/icon.svg',
    badge:'/icon.svg',
    tag:data.tag,
    data:{url:data.url||'/'}
  }));
});
self.addEventListener('notificationclick',event=>{
  event.notification.close();
  event.waitUntil(self.clients.matchAll({type:'window',includeUncontrolled:true}).then(clients=>{
    const url=new URL(event.notification.data?.url||'/',self.location.origin).href;
    const existing=clients.find(client=>client.url===url);
    if(existing)return existing.focus();
    return self.clients.openWindow(url);
  }));
});
"#;

const MANIFEST: &str = r##"{
  "name":"Cheep",
  "short_name":"Cheep",
  "description":"A focused conversation server",
  "start_url":"/",
  "scope":"/",
  "display":"standalone",
  "background_color":"#ffffff",
  "theme_color":"#0f766e",
  "icons":[{"src":"/icon.svg","sizes":"any","type":"image/svg+xml","purpose":"any maskable"}]
}"##;

const ICON: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 192 192">
  <rect width="192" height="192" rx="42" fill="#0f766e"/>
  <path d="M47 82c15-35 62-39 85-4 20 30-1 70-39 70-21 0-43-11-49-28l22-10c4 11 16 18 28 17 20-1 29-23 16-36-9-9-25-11-37-3l10 18-36-8 11-32 10 16z" fill="#fff"/>
  <circle cx="124" cy="85" r="5" fill="#0f766e"/>
</svg>"##;

pub fn derive_vapid_public_key(private_key: &str) -> Result<String, sad_web_push::WebPushError> {
    VapidSignatureBuilder::from_base64_no_sub(private_key)
        .map(|builder| URL_SAFE_NO_PAD.encode(builder.get_public_key()))
}

pub async fn config(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    if current_user(&state, &headers).await?.is_none() {
        return Err(AppError::unauthorized());
    }
    Ok(Json(serde_json::json!({"publicKey": state.vapid_public_key})).into_response())
}

pub async fn subscribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(subscription): Json<SubscriptionInfo>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Err(AppError::unauthorized());
    };
    if subscription.endpoint.is_empty()
        || subscription.keys.p256dh.is_empty()
        || subscription.keys.auth.is_empty()
    {
        return Err(AppError::bad_request("invalid push subscription"));
    }
    let serialized = serde_json::to_string(&subscription).map_err(|error| {
        eprintln!("could not serialize push subscription: {error}");
        AppError::internal("could not save push subscription")
    })?;
    db_call(&state, move |db| {
        db::save_push_subscription(db, user.id, &subscription.endpoint, &serialized)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub async fn unsubscribe(
    State(state): State<AppState>,
    headers: HeaderMap,
    Json(subscription): Json<SubscriptionInfo>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Err(AppError::unauthorized());
    };
    db_call(&state, move |db| {
        db::delete_push_subscription(db, user.id, &subscription.endpoint)
    })
    .await?;
    Ok(StatusCode::NO_CONTENT.into_response())
}

pub async fn notify_mentions(
    state: AppState,
    content: String,
    thread_id: i64,
    message_id: i64,
    author_id: i64,
    author_name: String,
    thread_name: String,
) {
    let content_for_query = content.clone();
    let recipients = match db_call(&state, move |db| {
        db::mentioned_user_ids(db, &content_for_query, thread_id, author_id)
    })
    .await
    {
        Ok(recipients) => recipients
            .into_iter()
            .filter(|user_id| !state.is_thread_active(*user_id, thread_id))
            .collect::<Vec<_>>(),
        Err(error) => {
            eprintln!(
                "could not find push notification recipients: {}",
                error.message
            );
            return;
        }
    };
    let subscriptions = match db_call(&state, move |db| {
        db::load_push_subscriptions(db, &recipients)
    })
    .await
    {
        Ok(subscriptions) => subscriptions,
        Err(error) => {
            eprintln!("could not load push subscriptions: {}", error.message);
            return;
        }
    };
    let payload = serde_json::to_vec(&serde_json::json!({
        "title": format!("{} mentioned you in #{}", author_name, thread_name),
        "body": mask_spoilers(&content).chars().take(180).collect::<String>(),
        "url": format!("/threads/{thread_id}?message={message_id}"),
        "tag": format!("thread-{thread_id}")
    }))
    .unwrap_or_default();
    for serialized in subscriptions {
        let Ok(subscription) = serde_json::from_str::<SubscriptionInfo>(&serialized) else {
            eprintln!("could not deserialize push subscription");
            continue;
        };
        let mut signature =
            match VapidSignatureBuilder::from_base64(&state.vapid_private_key, &subscription) {
                Ok(signature) => signature,
                Err(error) => {
                    eprintln!("could not initialize VAPID signature: {error}");
                    continue;
                }
            };
        signature.add_claim("sub", state.vapid_subject.clone());
        let signature = match signature.build() {
            Ok(signature) => signature,
            Err(error) => {
                eprintln!("could not build VAPID signature: {error}");
                continue;
            }
        };
        let mut message = WebPushMessageBuilder::new(&subscription);
        message.set_payload(ContentEncoding::Aes128Gcm, &payload);
        message.set_vapid_signature(signature);
        let built = match message.build() {
            Ok(message) => message,
            Err(error) => {
                eprintln!("could not build push message: {error}");
                continue;
            }
        };
        if let Err(error) = state.web_push_client.send(built).await {
            eprintln!("could not send push notification: {error}");
        }
    }
}

pub async fn manifest() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "application/manifest+json")],
        MANIFEST,
    )
}

pub async fn service_worker() -> impl IntoResponse {
    (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "no-cache"),
        ],
        SERVICE_WORKER,
    )
}

pub async fn icon() -> impl IntoResponse {
    (
        [
            (header::CONTENT_TYPE, "image/svg+xml"),
            (header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        ICON,
    )
}
/// Push notifications show plain text, so hide `||spoiler||` contents there.
fn mask_spoilers(content: &str) -> String {
    let mut masked = String::with_capacity(content.len());
    let mut parts = content.split("||");
    masked.push_str(parts.next().unwrap_or_default());
    while let Some(inside) = parts.next() {
        match parts.next() {
            Some(after) => {
                masked.push_str("[spoiler]");
                masked.push_str(after);
            }
            None => {
                masked.push_str("||");
                masked.push_str(inside);
            }
        }
    }
    masked
}

#[cfg(test)]
mod tests {
    use super::mask_spoilers;

    #[test]
    fn notification_text_hides_spoilers() {
        assert_eq!(mask_spoilers("he ||dies|| at the end"), "he [spoiler] at the end");
        assert_eq!(mask_spoilers("||a|| and ||b||"), "[spoiler] and [spoiler]");
        assert_eq!(mask_spoilers("a || b"), "a || b");
        assert_eq!(mask_spoilers("plain"), "plain");
    }
}
