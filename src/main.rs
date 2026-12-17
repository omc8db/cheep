use std::{
    convert::Infallible,
    env,
    error::Error,
    net::SocketAddr,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
    time::Duration,
};

use axum::{
    Form, Router,
    extract::State,
    http::{StatusCode, header},
    response::{
        Html, IntoResponse, Redirect, Sse,
        sse::{Event, KeepAlive},
    },
    routing::{get, post},
};
use rusqlite::Connection;
use serde::Deserialize;
use tokio::{net::TcpListener, sync::broadcast};
use tokio_stream::{StreamExt, wrappers::BroadcastStream};

const HTMX_JS: &str = include_str!("../static/htmx.min.js");
const SSE_JS: &str = include_str!("../static/sse.js");
const THIRD_PARTY_LICENSES: &str = include_str!("../static/THIRD_PARTY_LICENSES.txt");

#[derive(Clone)]
struct AppState {
    db: Arc<Mutex<Connection>>,
    messages: broadcast::Sender<String>,
}

struct Message {
    content: String,
    created_at: String,
}

#[derive(Deserialize)]
struct MessageForm {
    message: String,
}

fn open_database(path: &Path) -> Result<Connection, Box<dyn Error>> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }

    let db = Connection::open(path)?;
    db.execute_batch(
        "
        PRAGMA journal_mode = WAL;
        PRAGMA synchronous = NORMAL;
        PRAGMA busy_timeout = 5000;
        PRAGMA wal_autocheckpoint = 1000;
        PRAGMA journal_size_limit = 67108864;
        PRAGMA cache_size = -4096;
        PRAGMA mmap_size = 0;
        PRAGMA temp_store = MEMORY;
        PRAGMA foreign_keys = ON;

        CREATE TABLE IF NOT EXISTS messages (
            id INTEGER PRIMARY KEY,
            content TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        );
        ",
    )?;
    Ok(db)
}

fn load_messages(db: &Connection) -> rusqlite::Result<Vec<Message>> {
    let mut statement = db.prepare(
        "SELECT content, created_at
         FROM messages
         ORDER BY id ASC",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(Message {
            content: row.get(0)?,
            created_at: row.get(1)?,
        })
    })?;

    rows.collect()
}

fn insert_message(db: &Connection, content: &str) -> rusqlite::Result<Message> {
    db.execute("INSERT INTO messages (content) VALUES (?1)", [content])?;
    let id = db.last_insert_rowid();
    let created_at = db.query_row(
        "SELECT created_at FROM messages WHERE id = ?1",
        [id],
        |row| row.get(0),
    )?;

    Ok(Message {
        content: content.to_owned(),
        created_at,
    })
}

fn escape_html(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#x27;")
}

fn message_fragment(message: &Message) -> String {
    format!(
        r#"<article><time>{}</time><p>{}</p></article>"#,
        escape_html(&message.created_at),
        escape_html(&message.content)
    )
}

fn render_page(messages: &[Message]) -> String {
    let message_html = messages
        .iter()
        .map(message_fragment)
        .collect::<Vec<_>>()
        .join("");

    format!(
        r#"<!doctype html>
<html lang="en">
<head>
  <meta charset="utf-8">
  <meta name="viewport" content="width=device-width, initial-scale=1">
  <title>cheep</title>
  <style>
    :root {{ color-scheme: light dark; font-family: sans-serif; }}
    body {{ margin: 0; background: #f5f5f5; color: #222; }}
    main {{ max-width: 42rem; margin: 0 auto; padding: 1.25rem; }}
    h1 {{ margin: 0 0 1rem; font-size: 1.5rem; }}
    #messages {{ min-height: 12rem; margin-bottom: 1rem; }}
    article {{ padding: .75rem; margin-bottom: .5rem; background: white; border-radius: .35rem; }}
    article p {{ margin: .25rem 0 0; white-space: pre-wrap; overflow-wrap: anywhere; }}
    time {{ color: #666; font-size: .75rem; }}
    form {{ display: flex; gap: .5rem; }}
    input {{ flex: 1; min-width: 0; padding: .65rem; }}
    button {{ padding: .65rem 1rem; }}
    @media (prefers-color-scheme: dark) {{
      body {{ background: #171717; color: #eee; }}
      article {{ background: #292929; }}
      time {{ color: #aaa; }}
    }}
  </style>
</head>
<body>
  <main>
    <h1>cheep</h1>
    <section id="messages" hx-ext="sse"
      sse-connect="/events" sse-swap="message" hx-swap="beforeend">
      {message_html}
    </section>
    <form hx-post="/messages" hx-swap="none"
      hx-on::after-request="this.reset()">
      <input name="message" maxlength="4096" required autocomplete="off"
        aria-label="Message" placeholder="Write a message">
      <button type="submit">Send</button>
    </form>
  </main>
  <script src="/htmx.js"></script>
  <script src="/sse.js"></script>
</body>
</html>"#
    )
}

async fn index(State(state): State<AppState>) -> Result<Html<String>, (StatusCode, String)> {
    let db = Arc::clone(&state.db);
    let messages = tokio::task::spawn_blocking(move || {
        let db = db.lock().expect("database mutex poisoned");
        load_messages(&db)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "task failed".into()))?
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not read messages".into(),
        )
    })?;

    Ok(Html(render_page(&messages)))
}

async fn create_message(
    State(state): State<AppState>,
    Form(form): Form<MessageForm>,
) -> Result<StatusCode, (StatusCode, String)> {
    let content = form.message.trim().to_owned();
    if content.is_empty() || content.len() > 4096 {
        return Err((StatusCode::BAD_REQUEST, "invalid message".into()));
    }

    let db = Arc::clone(&state.db);
    let message = tokio::task::spawn_blocking(move || {
        let db = db.lock().expect("database mutex poisoned");
        insert_message(&db, &content)
    })
    .await
    .map_err(|_| (StatusCode::INTERNAL_SERVER_ERROR, "task failed".into()))?
    .map_err(|_| {
        (
            StatusCode::INTERNAL_SERVER_ERROR,
            "could not save message".into(),
        )
    })?;

    let _ = state.messages.send(message_fragment(&message));
    Ok(StatusCode::NO_CONTENT)
}

async fn events(
    State(state): State<AppState>,
) -> Sse<impl tokio_stream::Stream<Item = Result<Event, Infallible>>> {
    let receiver = state.messages.subscribe();
    let stream = BroadcastStream::new(receiver).filter_map(|result| {
        result
            .ok()
            .map(|message| Ok::<Event, Infallible>(Event::default().event("message").data(message)))
    });

    Sse::new(stream).keep_alive(
        KeepAlive::new()
            .interval(Duration::from_secs(15))
            .text("keep-alive"),
    )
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

#[tokio::main]
async fn main() -> Result<(), Box<dyn Error>> {
    let db_path = env::var_os("CHEEP_DB_PATH")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("cheep.db"));
    let bind = env::var("CHEEP_BIND").unwrap_or_else(|_| "0.0.0.0:3000".into());

    let db = open_database(&db_path)?;
    let (messages, _) = broadcast::channel(128);
    let state = AppState {
        db: Arc::new(Mutex::new(db)),
        messages,
    };

    let app = Router::new()
        .route("/", get(index))
        .route("/messages", post(create_message))
        .route("/events", get(events))
        .route("/htmx.js", get(htmx_js))
        .route("/sse.js", get(sse_js))
        .route("/licenses.txt", get(licenses))
        .route("/favicon.ico", get(favicon))
        .with_state(state);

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
        let path = env::temp_dir().join(format!("cheep-test-{}.db", std::process::id()));
        let db = open_database(&path).expect("database should initialize");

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
        let _ = std::fs::remove_file(path.with_extension("db-shm"));
        let _ = std::fs::remove_file(path.with_extension("db-wal"));
    }

    #[test]
    fn message_html_is_escaped() {
        assert_eq!(escape_html("<b>&\"'>"), "&lt;b&gt;&amp;&quot;&#x27;&gt;");
    }
}
