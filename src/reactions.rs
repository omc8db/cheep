use std::{collections::HashMap, sync::Arc};

use axum::{
    extract::{Path, State},
    http::{HeaderMap, StatusCode, header},
    response::{Html, IntoResponse, Redirect, Response},
};
use axum_extra::extract::Multipart;

use crate::{
    AppError, AppState, auth::current_user, db, db_call, db_write, html,
    upload::save_reaction_emoji,
};

pub struct EmojiCatalog {
    names: HashMap<String, db::Emoji>,
    json: String,
    etag: String,
}

impl EmojiCatalog {
    pub fn new(emojis: Vec<db::Emoji>) -> Result<Self, serde_json::Error> {
        let json = serde_json::to_string(&emojis)?;
        let hash = json.bytes().fold(0xcbf29ce484222325_u64, |hash, byte| {
            (hash ^ u64::from(byte)).wrapping_mul(0x100000001b3)
        });
        Ok(Self {
            names: emojis
                .into_iter()
                .map(|emoji| (emoji.name.clone(), emoji))
                .collect(),
            json,
            etag: format!("\"{hash:016x}\""),
        })
    }

    pub fn find(&self, name: &str) -> Option<&db::Emoji> {
        self.names.get(name)
    }
}

async fn update_catalog<T, F>(state: &AppState, change: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce(&rusqlite::Connection) -> rusqlite::Result<T> + Send + 'static,
{
    let catalog = Arc::clone(&state.emoji_catalog);
    let (result, emojis) = db_write(state, move |db| {
        let transaction = db.unchecked_transaction()?;
        let result = change(&transaction)?;
        let emojis = db::load_emojis(&transaction)?;
        transaction.commit()?;
        Ok((result, emojis))
    })
    .await?;
    let next = EmojiCatalog::new(emojis).map_err(|error| {
        eprintln!("could not serialize emoji catalog: {error}");
        AppError::internal("could not serialize emoji catalog")
    })?;
    *catalog
        .write()
        .map_err(|_| AppError::internal("emoji catalog lock poisoned"))? = Arc::new(next);
    Ok(result)
}

pub async fn catalog(
    State(state): State<AppState>,
    headers: HeaderMap,
) -> Result<Response, AppError> {
    if current_user(&state, &headers).await?.is_none() {
        return Err(AppError::unauthorized());
    }
    let catalog = state.emoji_catalog()?;
    let not_modified = headers
        .get(header::IF_NONE_MATCH)
        .and_then(|value| value.to_str().ok())
        .is_some_and(|value| {
            value.split(',').any(|tag| {
                let tag = tag.trim();
                tag == "*" || tag.strip_prefix("W/").unwrap_or(tag) == catalog.etag
            })
        });
    let response_headers = [
        (
            header::CONTENT_TYPE,
            "application/json; charset=utf-8".to_owned(),
        ),
        (header::CACHE_CONTROL, "private, no-cache".to_owned()),
        (header::ETAG, catalog.etag.clone()),
    ];
    Ok(if not_modified {
        (StatusCode::NOT_MODIFIED, response_headers, "").into_response()
    } else {
        (StatusCode::OK, response_headers, catalog.json.clone()).into_response()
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
    update_catalog(&state, move |db| {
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
    let filename = update_catalog(&state, move |db| db::delete_custom_emoji(db, emoji_id)).await?;
    if let Some(filename) = filename {
        let path = state.upload_dir.join("reactions").join(filename);
        let _ = tokio::fs::remove_file(path).await;
    }
    Ok(Redirect::to("/reactions").into_response())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::RwLock;

    fn change_catalog<T>(
        db: &rusqlite::Connection,
        catalog: &RwLock<Arc<EmojiCatalog>>,
        change: impl FnOnce(&rusqlite::Connection) -> rusqlite::Result<T>,
    ) -> Result<T, AppError> {
        let transaction = db.unchecked_transaction().map_err(AppError::database)?;
        let result = change(&transaction).map_err(AppError::database)?;
        let next = EmojiCatalog::new(db::load_emojis(&transaction).map_err(AppError::database)?)
            .map_err(|error| {
                eprintln!("could not serialize emoji catalog: {error}");
                AppError::internal("could not serialize emoji catalog")
            })?;
        transaction.commit().map_err(AppError::database)?;
        *catalog
            .write()
            .map_err(|_| AppError::internal("emoji catalog lock poisoned"))? = Arc::new(next);
        Ok(result)
    }

    #[test]
    fn catalog_tracks_custom_reaction_changes_and_failed_updates() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE emojis (id INTEGER PRIMARY KEY, name TEXT UNIQUE, unicode TEXT, filename TEXT);
             INSERT INTO emojis VALUES (1, 'bird', '🐦', NULL);",
        )
        .unwrap();
        let initial = Arc::new(EmojiCatalog::new(db::load_emojis(&db).unwrap()).unwrap());
        let catalog = RwLock::new(Arc::clone(&initial));

        let id = change_catalog(&db, &catalog, |db| {
            db::create_custom_emoji(db, "party", "party.png")
        })
        .unwrap();
        let added = Arc::clone(&catalog.read().unwrap());
        assert!(initial.find("party").is_none());
        assert_eq!(
            added.find("party").unwrap().filename.as_deref(),
            Some("party.png")
        );
        assert_ne!(initial.etag, added.etag);
        assert!(added.json.contains("\"name\":\"party\""));

        assert!(
            change_catalog(&db, &catalog, |db| {
                db::create_custom_emoji(db, "party", "duplicate.png")
            })
            .is_err()
        );
        assert!(Arc::ptr_eq(&added, &catalog.read().unwrap()));

        change_catalog(&db, &catalog, |db| db::delete_custom_emoji(db, id)).unwrap();
        let deleted = catalog.read().unwrap();
        assert!(deleted.find("party").is_none());
        assert!(deleted.find("bird").is_some());
        assert_eq!(deleted.etag, initial.etag);
    }
}
