mod admin;
mod auth;
mod chat;
mod db;
mod html;
mod reactions;
mod search;
mod upload;

use std::{
    env,
    error::Error,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};

use axum::{
    Router,
    extract::Request,
    http::{StatusCode, header},
    middleware,
    response::{IntoResponse, Redirect, Response},
    routing::{get, post},
};
use rusqlite::Connection;
use tokio::{net::TcpListener, sync::broadcast};

const HTMX_JS: &str = include_str!("../static/htmx.min.js");
const SSE_JS: &str = include_str!("../static/sse.js");
const THIRD_PARTY_LICENSES: &str = include_str!("../static/THIRD_PARTY_LICENSES.txt");

#[derive(Clone)]
pub struct AppState {
    db: Arc<Mutex<Connection>>,
    messages: broadcast::Sender<LiveMessage>,
    thread_updates: broadcast::Sender<()>,
    upload_dir: PathBuf,
    max_upload_bytes: usize,
    secure_cookies: bool,
}

#[derive(Clone)]
pub struct LiveMessage {
    pub thread_id: i64,
    pub event: String,
    pub data: String,
}

pub struct AppError {
    status: StatusCode,
    message: String,
}

impl AppError {
    pub fn bad_request(message: &str) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message: message.to_owned(),
        }
    }

    pub fn internal(message: &str) -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: message.to_owned(),
        }
    }

    fn database(error: rusqlite::Error) -> Self {
        eprintln!("database error: {error}");
        Self::internal("database error")
    }

    fn task(error: tokio::task::JoinError) -> Self {
        eprintln!("task error: {error}");
        Self::internal("task failed")
    }

    pub fn not_found() -> Self {
        Self {
            status: StatusCode::NOT_FOUND,
            message: "not found".into(),
        }
    }

    pub fn unauthorized() -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            message: "authentication required".into(),
        }
    }
}

impl IntoResponse for AppError {
    fn into_response(self) -> Response {
        (self.status, self.message).into_response()
    }
}

pub async fn db_call<T, F>(state: &AppState, f: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce(&Connection) -> Result<T, rusqlite::Error> + Send + 'static,
{
    let db = Arc::clone(&state.db);
    tokio::task::spawn_blocking(move || {
        let db = db
            .lock()
            .map_err(|_| AppError::internal("database lock poisoned"))?;
        f(&db).map_err(AppError::database)
    })
    .await
    .map_err(AppError::task)?
}

async fn htmx_js() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        HTMX_JS,
    )
}

async fn sse_js() -> impl IntoResponse {
    (
        [(
            header::CONTENT_TYPE,
            "application/javascript; charset=utf-8",
        )],
        SSE_JS,
    )
}

async fn licenses() -> impl IntoResponse {
    (
        [(header::CONTENT_TYPE, "text/plain; charset=utf-8")],
        THIRD_PARTY_LICENSES,
    )
}

async fn favicon() -> Redirect {
    Redirect::temporary("/licenses.txt")
}

async fn request_logger(request: Request, next: middleware::Next) -> Response {
    let method = request.method().clone();
    let uri = request.uri().clone();
    println!("request start method={method} uri={uri}");
    let started = Instant::now();
    let response = next.run(request).await;
    println!(
        "request finish method={method} uri={uri} status={} duration_ms={:.3}",
        response.status(),
        started.elapsed().as_secs_f64() * 1000.0
    );
    response
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let db_path = env::var_os("CHEEP_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("cheep.sqlite3"));
    let bind = env::var("CHEEP_BIND").unwrap_or_else(|_| "0.0.0.0:3000".into());
    let upload_dir = env::var_os("CHEEP_UPLOADS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("uploads"));
    let max_upload_bytes = env::var("CHEEP_MAX_UPLOAD_BYTES")
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(25 * 1024 * 1024);
    let secure_cookies = env::var("CHEEP_SECURE_COOKIES")
        .ok()
        .is_some_and(|value| value.eq_ignore_ascii_case("true"));

    let db = db::open_database(&db_path)?;
    if env::var("CHEEP_SEED_TEST_DB")
        .ok()
        .is_some_and(|value| value == "1")
    {
        db::seed_test_database(&db)?;
    }
    let (messages, _) = broadcast::channel(128);
    let (thread_updates, _) = broadcast::channel(128);
    let state = AppState {
        db: Arc::new(Mutex::new(db)),
        messages,
        thread_updates,
        upload_dir: upload_dir.clone(),
        max_upload_bytes,
        secure_cookies,
    };

    let app = Router::new()
        .route("/", get(auth::index))
        .route("/login", get(auth::login_page).post(auth::login))
        .route("/register", get(auth::register_page).post(auth::register))
        .route("/logout", post(auth::logout))
        .route("/settings", get(auth::settings))
        .route("/settings/profile", post(auth::update_profile))
        .route("/settings/password", post(auth::change_password))
        .route("/users", get(admin::users))
        .route("/users/{id}/kick", post(admin::kick))
        .route("/users/{id}/role", post(admin::set_role))
        .route("/reactions", get(reactions::page).post(reactions::upload))
        .route("/reactions/{id}/delete", post(reactions::delete))
        .route("/threads", post(chat::create_thread))
        .route("/threads/{id}", get(chat::thread_page))
        .route(
            "/threads/{id}/messages",
            get(chat::older_messages).post(chat::create_message),
        )
        .route("/events", get(chat::events))
        .route("/messages/{id}/edit", get(chat::edit_page))
        .route("/messages/{id}", post(chat::edit_message))
        .route("/messages/{id}/delete", post(chat::delete_message))
        .route("/messages/{id}/react", post(chat::react))
        .route("/threads/{id}/mute", post(chat::toggle_mute))
        .route("/threads/{id}/archive", post(chat::toggle_archive))
        .route("/threads/read", post(chat::mark_all_read))
        .route("/search", get(search::search))
        .route("/search/results", get(search::search_results))
        .route("/htmx.js", get(htmx_js))
        .route("/sse.js", get(sse_js))
        .route("/licenses.txt", get(licenses))
        .route("/favicon.ico", get(favicon))
        .route("/uploads/{*path}", get(upload::serve))
        .with_state(state)
        .layer(middleware::from_fn(request_logger));

    let address: SocketAddr = bind.parse()?;
    let listener = TcpListener::bind(address).await?;
    println!("cheep listening on http://{address}");
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn database_uses_sd_card_friendly_pragmas() {
        let path = env::temp_dir().join(format!(
            "cheep-test-{}-{}.db",
            std::process::id(),
            rand::random::<u128>()
        ));
        let db = db::open_database(&path).expect("database should initialize");

        let journal_mode: String = db
            .query_row("PRAGMA journal_mode", [], |row| row.get(0))
            .unwrap();
        let synchronous: i64 = db
            .query_row("PRAGMA synchronous", [], |row| row.get(0))
            .unwrap();
        let wal_autocheckpoint: i64 = db
            .query_row("PRAGMA wal_autocheckpoint", [], |row| row.get(0))
            .unwrap();

        assert_eq!(journal_mode, "wal");
        assert_eq!(synchronous, 1);
        assert_eq!(wal_autocheckpoint, 1000);

        drop(db);
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::remove_file(path.with_extension("sqlite3-shm"));
        let _ = std::fs::remove_file(path.with_extension("sqlite3-wal"));
    }

    #[test]
    fn message_html_is_escaped() {
        assert_eq!(
            html::escape_html("<b>&\"'>"),
            "&lt;b&gt;&amp;&quot;&#x27;&gt;"
        );
    }

    #[test]
    fn reaction_json_deserializes() {
        let json = r#"[{"emoji_id":951,"name":"rocket","unicode":"🚀","filename":null,"count":1,"reactors":[{"name":"Admin Sparrow","picture":"https://i.pravatar.cc/128?img=1"}],"mine":true}]"#;
        let reactions: Vec<db::Reaction> = serde_json::from_str(json).unwrap();
        assert!(reactions[0].mine);
        assert_eq!(reactions[0].reactors[0].name, "Admin Sparrow");
    }
}
