mod admin;
mod auth;
mod chat;
mod db;
mod html;
mod notifications;
mod reactions;
mod search;
mod upload;

use std::{
    collections::{HashMap, VecDeque},
    env,
    error::Error,
    net::SocketAddr,
    path::PathBuf,
    sync::{Arc, Mutex, RwLock},
    time::{Duration, Instant},
};

use axum::{
    Router,
    extract::{DefaultBodyLimit, Request},
    http::{StatusCode, header},
    middleware,
    response::{IntoResponse, Redirect, Response},
    routing::{delete, get, post},
};
use rusqlite::Connection;
use tokio::{
    net::TcpListener,
    sync::{broadcast, mpsc, watch},
};

const HTMX_JS: &str = include_str!("../static/htmx.min.js");
const SSE_JS: &str = include_str!("../static/sse.js");
const CSS: &str = include_str!("templates/style.css");
const COMPOSER_JS: &str = include_str!("templates/composer.js");
const SHELL_JS: &str = include_str!("templates/shell-events.js");
const REACTION_JS: &str = include_str!("templates/reaction-picker.js");
const THIRD_PARTY_LICENSES: &str = include_str!("../static/THIRD_PARTY_LICENSES.txt");

// Asset hashes are computed at compile time, when
// standardlibrary hash functions are not yet available.
// Small compile-time implementation of FNV-1a
const fn asset_hash(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf29ce484222325_u64;
    let mut index = 0;
    while index < bytes.len() {
        hash = (hash ^ bytes[index] as u64).wrapping_mul(0x100000001b3);
        index += 1;
    }

    hash
}

const CSS_VERSION: u64 = asset_hash(CSS.as_bytes());
const HTMX_VERSION: u64 = asset_hash(HTMX_JS.as_bytes());
const SSE_VERSION: u64 = asset_hash(SSE_JS.as_bytes());
const COMPOSER_VERSION: u64 = asset_hash(COMPOSER_JS.as_bytes());
const SHELL_VERSION: u64 = asset_hash(SHELL_JS.as_bytes());
const REACTION_VERSION: u64 = asset_hash(REACTION_JS.as_bytes());

type LoginAttempts = HashMap<String, VecDeque<(Instant, u128)>>;

#[derive(Clone)]
pub struct AppState {
    db: db::Database,
    post_messages: mpsc::Sender<LiveMessage>,
    emoji_catalog: Arc<RwLock<Arc<reactions::EmojiCatalog>>>,
    messages: broadcast::Sender<LiveMessage>,
    thread_updates: broadcast::Sender<ThreadUpdate>,
    shutdown: watch::Sender<bool>,
    upload_dir: PathBuf,
    secure_cookies: bool,
    server_name: String,
    login_attempts: Arc<Mutex<LoginAttempts>>,
    dummy_password_hash: String,
    active_threads: Arc<Mutex<HashMap<(i64, i64), usize>>>,
    vapid_private_key: String,
    vapid_public_key: String,
    vapid_subject: String,
    web_push_client: sad_web_push::HyperWebPushClient,
}

#[derive(Clone)]
pub struct LiveMessage {
    pub thread_id: i64,
    pub message_id: i64,
    pub event: String,
    pub data: String,
}

#[derive(Clone)]
pub enum ThreadUpdate {
    Reload,
    Activity { thread_id: i64, author_id: i64 },
}

pub struct ThreadPresence {
    state: AppState,
    user_id: i64,
    thread_id: i64,
}

impl Drop for ThreadPresence {
    fn drop(&mut self) {
        let Ok(mut active) = self.state.active_threads.lock() else {
            eprintln!("thread presence lock poisoned");
            return;
        };
        let key = (self.user_id, self.thread_id);
        if let Some(count) = active.get_mut(&key) {
            *count -= 1;
            if *count == 0 {
                active.remove(&key);
            }
        }
    }
}

impl AppState {
    pub fn emoji_catalog(&self) -> Result<Arc<reactions::EmojiCatalog>, AppError> {
        self.emoji_catalog
            .read()
            .map(|catalog| Arc::clone(&catalog))
            .map_err(|_| AppError::internal("emoji catalog lock poisoned"))
    }

    pub fn track_thread(
        &self,
        user_id: i64,
        thread_id: i64,
    ) -> Result<Arc<ThreadPresence>, AppError> {
        let mut active = self
            .active_threads
            .lock()
            .map_err(|_| AppError::internal("thread presence lock poisoned"))?;
        *active.entry((user_id, thread_id)).or_default() += 1;
        drop(active);
        Ok(Arc::new(ThreadPresence {
            state: self.clone(),
            user_id,
            thread_id,
        }))
    }

    pub fn is_thread_active(&self, user_id: i64, thread_id: i64) -> bool {
        self.active_threads
            .lock()
            .is_ok_and(|active| active.contains_key(&(user_id, thread_id)))
    }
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
    state.db.read(f).await.map_err(database_error)
}

pub async fn db_write<T, F>(state: &AppState, f: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce(&Connection) -> Result<T, rusqlite::Error> + Send + 'static,
{
    state.db.write(f).await.map_err(database_error)
}

pub async fn db_search<T, F>(state: &AppState, f: F) -> Result<T, AppError>
where
    T: Send + 'static,
    F: FnOnce(&Connection) -> Result<T, rusqlite::Error> + Send + 'static,
{
    state.db.search(f).await.map_err(database_error)
}

fn database_error(error: db::DatabaseError) -> AppError {
    eprintln!("{error}");
    match error {
        db::DatabaseError::Query(error) => AppError::database(error),
        _ => AppError::internal("database unavailable"),
    }
}

fn start_sse_batcher(messages: broadcast::Sender<LiveMessage>) -> mpsc::Sender<LiveMessage> {
    const CAPACITY: usize = 32;
    const MAX_LATENCY: Duration = Duration::from_millis(25);
    let (sender, mut receiver) = mpsc::channel(CAPACITY * 2);
    tokio::spawn(async move {
        let mut batch: Vec<LiveMessage> = Vec::with_capacity(CAPACITY);
        while let Some(message) = receiver.recv().await {
            batch.push(message);
            let deadline = tokio::time::Instant::now() + MAX_LATENCY;
            while batch.len() < CAPACITY {
                match tokio::time::timeout_at(deadline, receiver.recv()).await {
                    Ok(Some(message)) => batch.push(message),
                    _ => break,
                }
            }
            let mut grouped: HashMap<(i64, String), (i64, String)> = HashMap::new();
            for message in batch.drain(..) {
                let group = grouped
                    .entry((message.thread_id, message.event.clone()))
                    .or_default();
                group.0 = group.0.max(message.message_id);
                group.1.push_str(&message.data);
            }
            for ((thread_id, event), (message_id, data)) in grouped {
                let _ = messages.send(LiveMessage {
                    thread_id,
                    message_id,
                    event,
                    data,
                });
            }
        }
    });
    sender
}

pub async fn queue_message_post(state: &AppState, post: db::MessagePost) -> Result<i64, AppError> {
    state
        .db
        .queue_message_post(post)
        .await
        .map_err(database_error)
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
    Redirect::temporary("/icon.svg")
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
    #[cfg(unix)]
    let terminate = tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())?;

    let db_path = env::var_os("CHEEP_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("cheep.sqlite3"));
    let bind = env::var("CHEEP_BIND").unwrap_or_else(|_| "0.0.0.0:3000".into());
    let upload_dir = env::var_os("CHEEP_UPLOADS_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("uploads"));
    let secure_cookies = env::var("CHEEP_SECURE_COOKIES")
        .ok()
        .is_some_and(|value| value.eq_ignore_ascii_case("true"));
    let server_name = env::var("CHEEP_SERVER_NAME").unwrap_or_else(|_| "Cheep".into());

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
    let web_push = db::load_web_push_config(&db)?;
    let vapid_public_key = notifications::derive_vapid_public_key(&web_push.private_key)
        .map_err(|error| format!("invalid stored VAPID private key: {error}"))?;
    let emoji_catalog = reactions::EmojiCatalog::new(db::load_emojis(&db)?)?;
    let (messages, _) = broadcast::channel(128);
    let (thread_updates, _) = broadcast::channel(128);
    let (shutdown, _) = watch::channel(false);
    let post_messages = start_sse_batcher(messages.clone());
    drop(db);
    let database = db::Database::open(&db_path)?;
    let state = AppState {
        db: database,
        post_messages,
        emoji_catalog: Arc::new(RwLock::new(Arc::new(emoji_catalog))),
        messages,
        thread_updates,
        shutdown: shutdown.clone(),
        upload_dir: upload_dir.clone(),
        secure_cookies,
        server_name,
        login_attempts: Arc::new(Mutex::new(HashMap::new())),
        dummy_password_hash: auth::hash_password("dummy password for absent accounts")
            .map_err(|_| "could not initialize login verification")?,
        active_threads: Arc::new(Mutex::new(HashMap::new())),
        vapid_public_key,
        vapid_private_key: web_push.private_key,
        vapid_subject: format!("mailto:{}", web_push.admin_email),
        web_push_client: sad_web_push::HyperWebPushClient::new()?,
    };

    let app = Router::new()
        .route("/", get(auth::index))
        .route("/login", get(auth::login_page).post(auth::login))
        .route("/invite/new", get(auth::new_invite))
        .route("/invites", post(auth::create_invite))
        .route("/invites/{code}/qr", get(auth::invite_qr))
        .route(
            "/invite/{code}",
            get(auth::invite_page).post(auth::register_from_invite),
        )
        .route("/logout", post(auth::logout))
        .route("/settings", get(auth::settings))
        .route(
            "/settings/profile",
            post(auth::update_profile).layer(DefaultBodyLimit::disable()),
        )
        .route("/settings/password", post(auth::change_password))
        .route("/users", get(admin::users))
        .route("/users/{id}/kick", post(admin::kick))
        .route("/users/{id}/role", post(admin::set_role))
        .route(
            "/reactions",
            get(reactions::page)
                .post(reactions::upload)
                .layer(DefaultBodyLimit::disable()),
        )
        .route("/emoji-catalog", get(reactions::catalog))
        .route("/reactions/{id}/delete", post(reactions::delete))
        .route("/threads", post(chat::create_thread))
        .route("/threads/{id}", get(chat::thread_page))
        .route(
            "/threads/{id}/messages",
            get(chat::older_messages)
                .post(chat::create_message)
                .layer(DefaultBodyLimit::disable()),
        )
        .route("/events", get(chat::events))
        .route("/push/config", get(notifications::config))
        .route("/push/subscribe", post(notifications::subscribe))
        .route("/push/unsubscribe", post(notifications::unsubscribe))
        .route("/manifest.webmanifest", get(notifications::manifest))
        .route("/service-worker.js", get(notifications::service_worker))
        .route("/icon.svg", get(notifications::icon))
        .route("/messages/{id}/edit", get(chat::edit_page))
        .route("/messages/{id}", post(chat::edit_message))
        .route("/messages/{id}/delete", post(chat::delete_message))
        .route("/messages/{id}/react", post(chat::react))
        .route(
            "/messages/{id}/reactions/{emoji_id}",
            delete(chat::remove_reaction),
        )
        .route(
            "/threads/{id}/notifications",
            post(chat::set_notification_preference),
        )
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
        .with_state(state)
        .layer(middleware::from_fn(request_logger));

    let address: SocketAddr = bind.parse()?;
    let listener = TcpListener::bind(address).await?;
    println!("cheep listening on http://{address}");
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal(
            shutdown,
            #[cfg(unix)]
            terminate,
        ))
        .await?;
    Ok(())
}

async fn shutdown_signal(
    shutdown: watch::Sender<bool>,
    #[cfg(unix)] mut terminate: tokio::signal::unix::Signal,
) {
    #[cfg(unix)]
    tokio::select! {
        result = tokio::signal::ctrl_c() => {
            if let Err(error) = result {
                eprintln!("failed to listen for Ctrl-C: {error}");
            }
        }
        _ = terminate.recv() => {}
    }

    #[cfg(not(unix))]
    if let Err(error) = tokio::signal::ctrl_c().await {
        eprintln!("failed to listen for Ctrl-C: {error}");
    }

    println!("shutting down");
    shutdown.send_replace(true);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_and_invite_registration() {
        let path =
            env::temp_dir().join(format!("cheep-accounts-{}.sqlite3", rand::random::<u128>()));
        assert!(db::open_database(&path, None).is_err());
        let admin = db::BootstrapAdmin {
            name: "Admin".into(),
            email: "ADMIN@example.test".into(),
            password: "password".into(),
        };
        let conn = db::open_database(&path, Some(&admin)).unwrap();
        let push_config = db::load_web_push_config(&conn).unwrap();
        assert_eq!(push_config.admin_email, "admin@example.test");
        assert!(notifications::derive_vapid_public_key(&push_config.private_key).is_ok());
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
        let invite = db::create_invite(&conn, owner.id).unwrap();
        assert_eq!(
            db::find_active_invite(&conn, &invite)
                .unwrap()
                .unwrap()
                .inviter_name,
            "Admin"
        );
        let (user_id, welcome_id) =
            db::register_from_invite(&conn, &invite, "Wren", "wren", "wren@example.test", "hash")
                .unwrap()
                .unwrap();
        assert_eq!(
            db::find_user_by_email(&conn, "wren@example.test")
                .unwrap()
                .unwrap()
                .role,
            "standard"
        );
        assert_eq!(
            db::find_user_by_login(&conn, "wren").unwrap().unwrap().id,
            user_id
        );
        assert_eq!(
            db::find_user_by_login(&conn, "wren@example.test")
                .unwrap()
                .unwrap()
                .id,
            user_id
        );
        assert!(db::find_active_invite(&conn, &invite).unwrap().is_none());
        assert!(
            db::register_from_invite(
                &conn,
                &invite,
                "Second",
                "second",
                "second@example.test",
                "hash",
            )
            .unwrap()
            .is_none()
        );
        let welcome = db::load_message(&conn, owner.id, welcome_id)
            .unwrap()
            .unwrap();
        assert_eq!(welcome.author_name, "System");
        assert_eq!(welcome.content, "Wren joined the server. Welcome!");
        assert!(db::set_user_role(&conn, owner.id, user_id, "admin").unwrap());
        drop(conn);
        let conn = db::open_database(&path, None).unwrap();
        assert_eq!(
            db::load_web_push_config(&conn).unwrap().private_key,
            push_config.private_key
        );
        assert_eq!(
            db::load_message(&conn, owner.id, welcome_id)
                .unwrap()
                .unwrap()
                .author_name,
            "System"
        );
        let expired = db::create_invite(&conn, owner.id).unwrap();
        conn.execute(
            "UPDATE invites SET expires_at = datetime('now', '-1 second') WHERE code = ?1",
            [&expired],
        )
        .unwrap();
        assert!(db::find_active_invite(&conn, &expired).unwrap().is_none());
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
                    'reactions_emoji_message_id',
                    'reactions_message_emoji_user'
                 )",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(indexed_tables, 5);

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
        let json = r#"[{"emoji_id":951,"name":"rocket","unicode":"🚀","filename":null,"count":1,"reactors":[{"id":2,"name":"Admin Sparrow","picture":"https://i.pravatar.cc/128?img=1"}],"mine":true}]"#;
        let reactions: Vec<db::Reaction> = serde_json::from_str(json).unwrap();
        assert!(reactions[0].mine);
        assert_eq!(reactions[0].reactors[0].id, 2);
        assert_eq!(reactions[0].reactors[0].name, "Admin Sparrow");
    }
}
