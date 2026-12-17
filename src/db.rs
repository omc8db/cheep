use std::{error::Error, path::Path};

use rusqlite::{Connection, OptionalExtension, params};

#[derive(Clone)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub password_hash: String,
    pub picture: Option<String>,
}

#[derive(Clone)]
pub struct Thread {
    pub id: i64,
    pub name: String,
    pub parent_id: Option<i64>,
}

#[derive(Clone)]
pub struct Message {
    pub id: i64,
    pub author_name: String,
    pub author_picture: Option<String>,
    pub created_at: String,
    pub content: String,
    pub attachments: Vec<Attachment>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Attachment {
    pub filename: String,
    pub original_name: String,
    pub content_type: String,
}

#[derive(Clone)]
pub struct SearchResult {
    pub id: i64,
    pub thread_id: i64,
    pub thread_name: String,
    pub created_at: String,
    pub content: String,
}

pub fn open_database(path: &Path) -> Result<Connection, Box<dyn Error>> {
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

        CREATE TABLE IF NOT EXISTS users (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            email TEXT NOT NULL UNIQUE,
            password_hash TEXT NOT NULL,
            picture TEXT,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        );

        CREATE TABLE IF NOT EXISTS sessions (
            id TEXT PRIMARY KEY,
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            expires_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS threads (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            parent_id INTEGER REFERENCES threads(id) ON DELETE SET NULL
        );

        INSERT OR IGNORE INTO threads (id, name, parent_id)
        VALUES (1, 'General', NULL);

        CREATE TABLE IF NOT EXISTS messages (
            id INTEGER PRIMARY KEY,
            thread_id INTEGER REFERENCES threads(id) ON DELETE CASCADE,
            user_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            content TEXT NOT NULL,
            attachments TEXT NOT NULL DEFAULT '[]'
        );

        ",
    )?;

    migrate_legacy_threads(&db)?;
    migrate_legacy_messages(&db)?;
    db.execute_batch(
        "
        CREATE INDEX IF NOT EXISTS messages_thread_id ON messages(thread_id, id);
        CREATE INDEX IF NOT EXISTS messages_created_at ON messages(created_at);

        INSERT OR IGNORE INTO users (name, email, password_hash)
        VALUES ('Legacy', 'legacy@localhost', '!');

        UPDATE messages
        SET thread_id = 1
        WHERE thread_id IS NULL;

        UPDATE messages
        SET user_id = (SELECT id FROM users WHERE email = 'legacy@localhost')
        WHERE user_id IS NULL;

        UPDATE threads
        SET last_message_id = (
            SELECT MAX(id) FROM messages WHERE thread_id = threads.id
        );

        CREATE VIRTUAL TABLE IF NOT EXISTS messages_fts USING fts5(
            content,
            content='messages',
            content_rowid='id'
        );

        CREATE TRIGGER IF NOT EXISTS messages_ai AFTER INSERT ON messages BEGIN
            INSERT INTO messages_fts(rowid, content)
            VALUES (new.id, new.content);
        END;

        CREATE TRIGGER IF NOT EXISTS messages_ad AFTER DELETE ON messages BEGIN
            INSERT INTO messages_fts(messages_fts, rowid, content)
            VALUES ('delete', old.id, old.content);
        END;

        CREATE TRIGGER IF NOT EXISTS messages_au AFTER UPDATE OF content ON messages BEGIN
            INSERT INTO messages_fts(messages_fts, rowid, content)
            VALUES ('delete', old.id, old.content);
            INSERT INTO messages_fts(rowid, content)
            VALUES (new.id, new.content);
        END;

        INSERT INTO messages_fts(messages_fts) VALUES ('rebuild');
        ",
    )?;

    Ok(db)
}

fn migrate_legacy_messages(db: &Connection) -> rusqlite::Result<()> {
    let columns = db
        .prepare("PRAGMA table_info(messages)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;

    if !columns.iter().any(|name| name == "thread_id") {
        db.execute(
            "ALTER TABLE messages ADD COLUMN thread_id INTEGER REFERENCES threads(id)",
            [],
        )?;
    }

    if !columns.iter().any(|name| name == "user_id") {
        db.execute(
            "ALTER TABLE messages ADD COLUMN user_id INTEGER REFERENCES users(id)",
            [],
        )?;
    }
    if !columns.iter().any(|name| name == "attachments") {
        db.execute(
            "ALTER TABLE messages ADD COLUMN attachments TEXT NOT NULL DEFAULT '[]'",
            [],
        )?;
    }
    Ok(())
}

fn migrate_legacy_threads(db: &Connection) -> rusqlite::Result<()> {
    let columns = db
        .prepare("PRAGMA table_info(threads)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !columns.iter().any(|name| name == "last_message_id") {
        db.execute(
            "ALTER TABLE threads ADD COLUMN last_message_id INTEGER REFERENCES messages(id)",
            [],
        )?;
    }
    Ok(())
}

pub fn find_user_by_email(db: &Connection, email: &str) -> rusqlite::Result<Option<User>> {
    db.query_row(
        "SELECT id, name, password_hash, picture
         FROM users WHERE email = ?1",
        [email],
        |row| {
            Ok(User {
                id: row.get(0)?,
                name: row.get(1)?,
                password_hash: row.get(2)?,
                picture: row.get(3)?,
            })
        },
    )
    .optional()
}

pub fn create_user(
    db: &Connection,
    name: &str,
    email: &str,
    password_hash: &str,
) -> rusqlite::Result<i64> {
    db.execute(
        "INSERT INTO users (name, email, password_hash) VALUES (?1, ?2, ?3)",
        params![name, email, password_hash],
    )?;
    Ok(db.last_insert_rowid())
}

pub fn update_user_profile(
    db: &Connection,
    user_id: i64,
    name: &str,
    picture: Option<&str>,
) -> rusqlite::Result<()> {
    if let Some(picture) = picture {
        db.execute(
            "UPDATE users SET name = ?1, picture = ?2 WHERE id = ?3",
            params![name, picture, user_id],
        )?;
    } else {
        db.execute(
            "UPDATE users SET name = ?1 WHERE id = ?2",
            params![name, user_id],
        )?;
    }
    Ok(())
}

pub fn update_user_password(
    db: &Connection,
    user_id: i64,
    password_hash: &str,
) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE users SET password_hash = ?1 WHERE id = ?2",
        params![password_hash, user_id],
    )?;
    Ok(())
}

pub fn find_user_by_session(db: &Connection, session_id: &str) -> rusqlite::Result<Option<User>> {
    db.query_row(
        "SELECT users.id, users.name, users.password_hash, users.picture
         FROM sessions
         JOIN users ON users.id = sessions.user_id
         WHERE sessions.id = ?1 AND sessions.expires_at > datetime('now')",
        [session_id],
        |row| {
            Ok(User {
                id: row.get(0)?,
                name: row.get(1)?,
                password_hash: row.get(2)?,
                picture: row.get(3)?,
            })
        },
    )
    .optional()
}

pub fn create_session(db: &Connection, user_id: i64, session_id: &str) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO sessions (id, user_id, expires_at)
         VALUES (?1, ?2, datetime('now', '+30 days'))",
        params![session_id, user_id],
    )?;
    Ok(())
}

pub fn delete_session(db: &Connection, session_id: &str) -> rusqlite::Result<()> {
    db.execute("DELETE FROM sessions WHERE id = ?1", [session_id])?;
    Ok(())
}

pub fn load_threads(db: &Connection) -> rusqlite::Result<Vec<Thread>> {
    let mut statement = db.prepare("SELECT id, name, parent_id FROM threads ORDER BY id")?;
    let rows = statement.query_map([], |row| {
        Ok(Thread {
            id: row.get(0)?,
            name: row.get(1)?,
            parent_id: row.get(2)?,
        })
    })?;
    rows.collect()
}

pub fn find_thread(db: &Connection, thread_id: i64) -> rusqlite::Result<Option<Thread>> {
    db.query_row(
        "SELECT id, name, parent_id FROM threads WHERE id = ?1",
        [thread_id],
        |row| {
            Ok(Thread {
                id: row.get(0)?,
                name: row.get(1)?,
                parent_id: row.get(2)?,
            })
        },
    )
    .optional()
}

pub fn create_thread(db: &Connection, name: &str, parent_id: Option<i64>) -> rusqlite::Result<i64> {
    db.execute(
        "INSERT INTO threads (name, parent_id) VALUES (?1, ?2)",
        params![name, parent_id],
    )?;
    Ok(db.last_insert_rowid())
}

pub fn load_messages(
    db: &Connection,
    thread_id: i64,
    before: Option<i64>,
    limit: i64,
) -> rusqlite::Result<Vec<Message>> {
    let mut statement = db.prepare(
        "SELECT messages.id, COALESCE(users.name, 'Legacy'),
                users.picture,
                messages.created_at, messages.content, messages.attachments
         FROM messages
         LEFT JOIN users ON users.id = messages.user_id
         WHERE messages.thread_id = ?1
           AND (?2 IS NULL OR messages.id <= ?2)
         ORDER BY messages.id DESC
         LIMIT ?3",
    )?;
    let rows = statement.query_map(params![thread_id, before, limit], |row| {
        let attachments: String = row.get(5)?;
        Ok(Message {
            id: row.get(0)?,
            author_name: row.get(1)?,
            author_picture: row.get(2)?,
            created_at: row.get(3)?,
            content: row.get(4)?,
            attachments: serde_json::from_str(&attachments).unwrap_or_default(),
        })
    })?;
    let mut messages = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    messages.reverse();
    Ok(messages)
}

pub fn load_messages_before(
    db: &Connection,
    thread_id: i64,
    before: i64,
    limit: i64,
) -> rusqlite::Result<Vec<Message>> {
    let mut statement = db.prepare(
        "SELECT messages.id, COALESCE(users.name, 'Legacy'),
                users.picture,
                messages.created_at, messages.content, messages.attachments
         FROM messages
         LEFT JOIN users ON users.id = messages.user_id
         WHERE messages.thread_id = ?1 AND messages.id < ?2
         ORDER BY messages.id DESC
         LIMIT ?3",
    )?;
    let rows = statement.query_map(params![thread_id, before, limit], |row| {
        let attachments: String = row.get(5)?;
        Ok(Message {
            id: row.get(0)?,
            author_name: row.get(1)?,
            author_picture: row.get(2)?,
            created_at: row.get(3)?,
            content: row.get(4)?,
            attachments: serde_json::from_str(&attachments).unwrap_or_default(),
        })
    })?;
    let mut messages = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    messages.reverse();
    Ok(messages)
}

pub fn load_message(db: &Connection, message_id: i64) -> rusqlite::Result<Option<Message>> {
    db.query_row(
        "SELECT messages.id, COALESCE(users.name, 'Legacy'),
                users.picture,
                messages.created_at, messages.content, messages.attachments
         FROM messages
         LEFT JOIN users ON users.id = messages.user_id
         WHERE messages.id = ?1",
        [message_id],
        |row| {
            let attachments: String = row.get(5)?;
            Ok(Message {
                id: row.get(0)?,
                author_name: row.get(1)?,
                author_picture: row.get(2)?,
                created_at: row.get(3)?,
                content: row.get(4)?,
                attachments: serde_json::from_str(&attachments).unwrap_or_default(),
            })
        },
    )
    .optional()
}

pub fn insert_message(
    db: &Connection,
    thread_id: i64,
    user_id: i64,
    content: &str,
) -> rusqlite::Result<i64> {
    db.execute(
        "INSERT INTO messages (thread_id, user_id, content)
         VALUES (?1, ?2, ?3)",
        params![thread_id, user_id, content],
    )?;
    let id = db.last_insert_rowid();
    db.execute(
        "UPDATE threads SET last_message_id = ?1 WHERE id = ?2",
        params![id, thread_id],
    )?;
    Ok(id)
}

pub fn update_message_attachments(
    db: &Connection,
    message_id: i64,
    attachments: &[Attachment],
) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE messages SET attachments = ?1 WHERE id = ?2",
        params![
            serde_json::to_string(attachments).unwrap_or_default(),
            message_id
        ],
    )?;
    Ok(())
}

pub fn delete_message(db: &Connection, message_id: i64) -> rusqlite::Result<()> {
    db.execute("DELETE FROM messages WHERE id = ?1", [message_id])?;
    Ok(())
}
