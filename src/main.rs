mod admin;
mod auth;
mod chat;
mod db;
mod html;
mod reactions;
mod search;
mod upload;

use std::{
    collections::{HashMap, VecDeque},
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
const CSS: &str = include_str!("templates/style.css");
const COMPOSER_JS: &str = include_str!("templates/composer.js");
const SHELL_JS: &str = include_str!("templates/shell-events.js");
const REACTION_JS: &str = include_str!("templates/reaction-picker.js");
const THIRD_PARTY_LICENSES: &str = include_str!("../static/THIRD_PARTY_LICENSES.txt");

type LoginAttempts = HashMap<String, VecDeque<(Instant, u128)>>;

#[derive(Clone)]
pub struct AppState {
    db: Arc<Mutex<Connection>>,
    messages: broadcast::Sender<LiveMessage>,
    thread_updates: broadcast::Sender<ThreadUpdate>,
    upload_dir: PathBuf,
    max_upload_bytes: usize,
    secure_cookies: bool,
    login_attempts: Arc<Mutex<LoginAttempts>>,
    dummy_password_hash: String,
}

#[derive(Clone)]
pub struct LiveMessage {
    pub thread_id: i64,
    pub event: String,
    pub data: String,
}

#[derive(Clone)]
pub enum ThreadUpdate {
    Reload,
    Activity { thread_id: i64, author_id: i64 },
}

#[derive(Debug)]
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

fn javascript(content: &'static str) -> impl IntoResponse {
    (
        [
            (
                header::CONTENT_TYPE,
                "application/javascript; charset=utf-8",
            ),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        content,
    )
}

async fn htmx_js() -> impl IntoResponse {
    javascript(HTMX_JS)
}

async fn sse_js() -> impl IntoResponse {
    javascript(SSE_JS)
}

async fn composer_js() -> impl IntoResponse {
    javascript(COMPOSER_JS)
}

async fn shell_js() -> impl IntoResponse {
    javascript(SHELL_JS)
}

async fn reaction_js() -> impl IntoResponse {
    javascript(REACTION_JS)
}

async fn style_css() -> impl IntoResponse {
    let css = format!("{CSS}{}", html::syntect_css());
    (
        [
            (header::CONTENT_TYPE, "text/css; charset=utf-8"),
            (header::CACHE_CONTROL, "public, max-age=31536000, immutable"),
        ],
        css,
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

async fn verification_gate(
    axum::extract::State(state): axum::extract::State<AppState>,
    request: Request,
    next: middleware::Next,
) -> Response {
    let path = request.uri().path();
    if matches!(
        path,
        "/" | "/logout"
            | "/htmx.js"
            | "/sse.js"
            | "/style.css"
            | "/composer.js"
            | "/shell-events.js"
            | "/reaction-picker.js"
    ) {
        return next.run(request).await;
    }
    match auth::current_user(&state, request.headers()).await {
        Ok(Some(user)) if user.role != "admin" && user.role != "standard" => {
            Redirect::to("/").into_response()
        }
        Ok(_) => next.run(request).await,
        Err(error) => error.into_response(),
    }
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

    let admin = match (
        env::var("CHEEP_ADMIN_USERNAME"),
        env::var("CHEEP_ADMIN_EMAIL"),
        env::var("CHEEP_ADMIN_PASSWORD"),
    ) {
        (Ok(name), Ok(email), Ok(password)) => Some(db::BootstrapAdmin {
            name,
            email,
            password,
        }),
        _ => None,
    };
    let db = db::open_database(&db_path, admin.as_ref())?;
    drop(admin);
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
        login_attempts: Arc::new(Mutex::new(HashMap::new())),
        dummy_password_hash: auth::hash_password("dummy password for absent accounts")
            .map_err(|_| "could not initialize login verification")?,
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
        .route("/emoji-catalog", get(reactions::catalog))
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
        .route("/threads/{id}/rename", post(chat::rename_thread))
        .route("/threads/{id}/archive", post(chat::toggle_archive))
        .route("/undo/{kind}/{id}", post(chat::undo))
        .route("/threads/read", post(chat::mark_all_read))
        .route("/threads/archived", get(chat::archived_threads))
        .route("/search", get(search::search))
        .route("/search/results", get(search::search_results))
        .route("/htmx.js", get(htmx_js))
        .route("/sse.js", get(sse_js))
        .route("/composer.js", get(composer_js))
        .route("/shell-events.js", get(shell_js))
        .route("/reaction-picker.js", get(reaction_js))
        .route("/style.css", get(style_css))
        .route("/licenses.txt", get(licenses))
        .route("/favicon.ico", get(favicon))
        .route("/uploads/{*path}", get(upload::serve))
        .layer(middleware::from_fn_with_state(
            state.clone(),
            verification_gate,
        ))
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
    fn bootstrap_registration_and_approval() {
        let path =
            env::temp_dir().join(format!("cheep-accounts-{}.sqlite3", rand::random::<u128>()));
        assert!(db::open_database(&path, None).is_err());
        let admin = db::BootstrapAdmin {
            name: "Admin".into(),
            email: "ADMIN@example.test".into(),
            password: "password".into(),
        };
        let conn = db::open_database(&path, Some(&admin)).unwrap();
        let owner = db::find_user_by_email(&conn, "admin@example.test")
            .unwrap()
            .unwrap();
        assert_eq!(owner.role, "admin");
        assert_eq!(
            db::find_user_by_email(&conn, "admin@example.test")
                .unwrap()
                .unwrap()
                .username,
            "admin"
        );
        let (user_id, request_id) =
            db::create_user(&conn, "Wren", "wren", "wren@example.test", "hash").unwrap();
        assert_eq!(
            db::find_user_by_email(&conn, "wren@example.test")
                .unwrap()
                .unwrap()
                .role,
            "unverified"
        );
        let request = db::load_message(&conn, owner.id, request_id)
            .unwrap()
            .unwrap();
        assert_eq!(request.author_name, "System");
        assert_eq!(
            request.content,
            "User Wren (wren@example.test) requested to join the server. An admin must approve."
        );
        assert!(
            db::set_user_role(&conn, owner.id, user_id, "admin")
                .unwrap()
                .is_none()
        );
        let approval_id = db::set_user_role(&conn, owner.id, user_id, "standard")
            .unwrap()
            .unwrap()
            .unwrap();
        let approval = db::load_message(&conn, owner.id, approval_id)
            .unwrap()
            .unwrap();
        assert_eq!(approval.author_name, "System");
        assert_eq!(approval.content, "Admin Admin approved Wren. Welcome!");
        assert_eq!(
            db::set_user_role(&conn, owner.id, user_id, "admin").unwrap(),
            Some(None)
        );
        drop(conn);
        let conn = db::open_database(&path, None).unwrap();
        assert_eq!(
            db::load_message(&conn, owner.id, request_id)
                .unwrap()
                .unwrap()
                .author_name,
            "System"
        );
        drop(conn);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn password_hashes_have_distinct_salts() {
        let first = auth::hash_password("same password").unwrap();
        let second = auth::hash_password("same password").unwrap();
        assert_ne!(first, second);
        let first = argon2::PasswordHash::new(&first).unwrap();
        let second = argon2::PasswordHash::new(&second).unwrap();
        assert_ne!(first.salt, second.salt);
    }

    #[test]
    fn database_uses_sd_card_friendly_pragmas() {
        let path = env::temp_dir().join(format!(
            "cheep-test-{}-{}.db",
            std::process::id(),
            rand::random::<u128>()
        ));
        let admin = db::BootstrapAdmin {
            name: "Admin".into(),
            email: "admin@example.test".into(),
            password: "password".into(),
        };
        let db = db::open_database(&path, Some(&admin)).expect("database should initialize");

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
        let system_id: i64 = db
            .query_row(
                "SELECT id FROM users WHERE email = 'system@localhost'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(system_id, 1);
        let has_obsolete_schema: bool = db
            .query_row(
                "SELECT EXISTS(
                    SELECT 1 FROM pragma_table_info('messages') WHERE name = 'is_system'
                 ) OR EXISTS(
                    SELECT 1 FROM sqlite_master WHERE name = 'messages_fts'
                 )",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert!(!has_obsolete_schema);
        let regex_match: bool = db
            .query_row("SELECT regexp('bird', 'A Bird message')", [], |row| {
                row.get(0)
            })
            .unwrap();
        assert!(regex_match);
        let indexed_tables: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master
                 WHERE type = 'index' AND name IN (
                    'messages_thread_created_at',
                    'messages_user_created_at',
                    'threads_parent_id',
                    'reactions_emoji_message_id'
                 )",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(indexed_tables, 4);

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
