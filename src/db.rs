use std::{error::Error, path::Path};

use argon2::{Argon2, PasswordHasher};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use regex::RegexBuilder;
use rusqlite::{Connection, OptionalExtension, functions::FunctionFlags, params};

#[derive(Clone)]
pub struct User {
    pub id: i64,
    pub name: String,
    pub username: String,
    pub email: String,
    pub password_hash: String,
    pub picture: Option<String>,
    pub role: String,
}

#[derive(Clone)]
pub struct Thread {
    pub id: i64,
    pub name: String,
    pub parent_id: Option<i64>,
    pub unread: bool,
    pub unread_count: i64,
    pub muted: bool,
    pub tagged: bool,
    pub archived: bool,
    pub last_message_id: i64,
}

#[derive(Clone)]
pub struct Message {
    pub id: i64,
    pub author_id: Option<i64>,
    pub author_name: String,
    pub author_picture: Option<String>,
    pub created_at: String,
    pub content: String,
    pub attachments: Vec<Attachment>,
    pub reactions: Vec<Reaction>,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Attachment {
    pub filename: String,
    pub original_name: String,
    pub content_type: String,
    pub preview_filename: Option<String>,
}

#[derive(Clone)]
pub struct SearchResult {
    pub id: i64,
    pub thread_id: i64,
    pub thread_name: String,
    pub message: Message,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Reaction {
    pub emoji_id: i64,
    pub name: String,
    pub unicode: Option<String>,
    pub filename: Option<String>,
    pub count: i64,
    pub reactors: Vec<Reactor>,
    #[serde(default)]
    pub mine: bool,
}

#[derive(Clone, serde::Serialize, serde::Deserialize)]
pub struct Reactor {
    pub id: i64,
    pub name: String,
    pub picture: Option<String>,
}

pub fn search_result_from_row(row: &rusqlite::Row<'_>) -> rusqlite::Result<SearchResult> {
    let attachments: String = row.get(8)?;
    let reactions: String = row.get(9)?;
    Ok(SearchResult {
        id: row.get(0)?,
        thread_id: row.get(1)?,
        thread_name: row.get(2)?,
        message: Message {
            id: row.get(0)?,
            author_id: row.get(3)?,
            author_name: row.get(4)?,
            author_picture: row.get(5)?,
            created_at: row.get(6)?,
            content: row.get(7)?,
            attachments: serde_json::from_str(&attachments).unwrap_or_default(),
            reactions: serde_json::from_str(&reactions).unwrap_or_default(),
        },
    })
}

#[derive(Clone, serde::Serialize)]
pub struct Emoji {
    pub id: i64,
    pub name: String,
    pub unicode: Option<String>,
    pub filename: Option<String>,
}

pub struct BootstrapAdmin {
    pub name: String,
    pub email: String,
    pub password: String,
}

pub struct WebPushConfig {
    pub private_key: String,
    pub admin_email: String,
}

#[derive(Clone)]
pub struct Invite {
    pub code: String,
    pub inviter_name: String,
}

pub fn open_database(
    path: &Path,
    admin: Option<&BootstrapAdmin>,
) -> Result<Connection, Box<dyn Error>> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }

    let db = Connection::open(path)?;
    db.create_scalar_function(
        "regexp",
        2,
        FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
        |context| {
            let pattern = context.get::<String>(0)?;
            let text = context.get::<String>(1)?;
            thread_local! {
                static LAST_REGEX: std::cell::RefCell<Option<(String, regex::Regex)>> =
                    const { std::cell::RefCell::new(None) };
            }
            LAST_REGEX.with(|cached| {
                if cached
                    .borrow()
                    .as_ref()
                    .is_none_or(|(stored, _)| stored != &pattern)
                {
                    let regex = RegexBuilder::new(&pattern)
                        .case_insensitive(true)
                        .build()
                        .map_err(|error| rusqlite::Error::UserFunctionError(Box::new(error)))?;
                    *cached.borrow_mut() = Some((pattern, regex));
                }
                Ok(cached.borrow().as_ref().unwrap().1.is_match(&text))
            })
        },
    )?;
    let is_new = !db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type = 'table' AND name = 'users')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if is_new {
        let admin = admin.ok_or("CHEEP_ADMIN_USERNAME, CHEEP_ADMIN_PASSWORD and CHEEP_ADMIN_EMAIL are required for a new database")?;
        if admin.name.trim().is_empty()
            || admin.name.len() > 100
            || !admin.email.trim().contains('@')
            || admin.email.trim().len() > 254
            || admin.email.trim().eq_ignore_ascii_case("system@localhost")
            || admin.password.len() < 8
            || admin.password.len() > 128
        {
            return Err("invalid bootstrap admin details".into());
        }
    }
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
        BEGIN IMMEDIATE;

        CREATE TABLE IF NOT EXISTS users (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            username TEXT NOT NULL UNIQUE,
            email TEXT NOT NULL UNIQUE,
            password_hash TEXT NOT NULL,
            picture TEXT,
            role TEXT NOT NULL DEFAULT 'standard',
            deleted_at TEXT,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        );

        CREATE TABLE IF NOT EXISTS sessions (
            id TEXT PRIMARY KEY,
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            expires_at TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS push_subscriptions (
            id INTEGER PRIMARY KEY,
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            endpoint TEXT NOT NULL UNIQUE,
            subscription TEXT NOT NULL,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
        );

        CREATE TABLE IF NOT EXISTS server_settings (
            key TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS invites (
            code TEXT PRIMARY KEY,
            created_by INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            expires_at TEXT NOT NULL,
            used_at TEXT,
            used_by INTEGER REFERENCES users(id) ON DELETE SET NULL
        );

        CREATE TABLE IF NOT EXISTS threads (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL,
            parent_id INTEGER REFERENCES threads(id) ON DELETE SET NULL,
            archived INTEGER NOT NULL DEFAULT 0,
            last_message_id INTEGER REFERENCES messages(id)
        );

        CREATE TABLE IF NOT EXISTS emojis (
            id INTEGER PRIMARY KEY,
            name TEXT NOT NULL UNIQUE,
            unicode TEXT,
            filename TEXT
        );

        CREATE TABLE IF NOT EXISTS reactions (
            message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            emoji_id INTEGER NOT NULL REFERENCES emojis(id) ON DELETE CASCADE,
            PRIMARY KEY (message_id, user_id, emoji_id)
        );

        CREATE INDEX IF NOT EXISTS reactions_message_id ON reactions(message_id);
        CREATE INDEX IF NOT EXISTS reactions_emoji_message_id
            ON reactions(emoji_id, message_id);

        CREATE TABLE IF NOT EXISTS last_seen (
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            thread_id INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
            message_id INTEGER REFERENCES messages(id) ON DELETE CASCADE,
            tagged INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (user_id, thread_id)
        );

        CREATE TABLE IF NOT EXISTS mutes (
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            thread_id INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
            PRIMARY KEY (user_id, thread_id)
        );

        CREATE TABLE IF NOT EXISTS messages (
            id INTEGER PRIMARY KEY,
            thread_id INTEGER REFERENCES threads(id) ON DELETE CASCADE,
            user_id INTEGER REFERENCES users(id) ON DELETE SET NULL,
            created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP,
            content TEXT NOT NULL,
            attachments TEXT NOT NULL DEFAULT '[]',
            deleted_at TEXT
        );

        CREATE INDEX IF NOT EXISTS messages_thread_id ON messages(thread_id, id);
        CREATE INDEX IF NOT EXISTS messages_thread_created_at
            ON messages(thread_id, created_at, id);
        CREATE INDEX IF NOT EXISTS messages_user_created_at
            ON messages(user_id, created_at, id);
        CREATE INDEX IF NOT EXISTS messages_created_at ON messages(created_at);
        CREATE INDEX IF NOT EXISTS threads_parent_id ON threads(parent_id);
        CREATE INDEX IF NOT EXISTS threads_archived_last_message
            ON threads(archived, last_message_id);
        CREATE INDEX IF NOT EXISTS users_role_name ON users(role, name);

        INSERT OR IGNORE INTO users (id, name, username, email, password_hash, role)
        VALUES (1, 'System', 'system', 'system@localhost', '!', 'system');
        UPDATE users SET role = 'standard' WHERE role = 'unverified';
        INSERT OR IGNORE INTO threads (id, name, parent_id)
        VALUES (1, 'General', NULL);
        ",
    )?;

    let message_id_required: bool = db.query_row(
        "SELECT \"notnull\" FROM pragma_table_info('last_seen') WHERE name = 'message_id'",
        [],
        |row| row.get(0),
    )?;
    if message_id_required {
        db.execute_batch(
            "CREATE TABLE last_seen_nullable (
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                thread_id INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
                message_id INTEGER REFERENCES messages(id) ON DELETE CASCADE,
                tagged INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (user_id, thread_id)
            );
            INSERT INTO last_seen_nullable SELECT user_id, thread_id, message_id, tagged FROM last_seen;
            DROP TABLE last_seen;
            ALTER TABLE last_seen_nullable RENAME TO last_seen;",
        )?;
    }

    seed_standard_emojis(&db)?;

    if is_new {
        let admin = admin.expect("bootstrap admin validated");
        let hash = Argon2::default()
            .hash_password(admin.password.as_bytes())
            .map_err(|_| "could not hash bootstrap password")?
            .to_string();
        db.execute(
            "INSERT INTO users (name, username, email, password_hash, role)
             VALUES (?1, ?2, ?3, ?4, 'admin')",
            params![
                admin.name.trim(),
                admin
                    .name
                    .trim()
                    .chars()
                    .filter(|character| character.is_ascii_alphanumeric() || *character == '_')
                    .collect::<String>()
                    .to_lowercase(),
                admin.email.trim().to_lowercase(),
                hash
            ],
        )?;
    }
    let has_vapid_key = db.query_row(
        "SELECT EXISTS(
                 SELECT 1 FROM server_settings WHERE key = 'vapid_private_key'
             )",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !has_vapid_key {
        db.execute(
            "INSERT INTO server_settings (key, value) VALUES ('vapid_private_key', ?1)",
            [generate_vapid_private_key()?],
        )?;
    }
    db.execute_batch("COMMIT")?;
    Ok(db)
}

fn generate_vapid_private_key() -> Result<String, &'static str> {
    for _ in 0..16 {
        let bytes = rand::random::<[u8; 32]>();
        if p256::SecretKey::from_slice(&bytes).is_ok() {
            return Ok(URL_SAFE_NO_PAD.encode(bytes));
        }
    }
    Err("could not generate VAPID private key")
}

pub fn load_web_push_config(db: &Connection) -> rusqlite::Result<WebPushConfig> {
    let private_key = db.query_row(
        "SELECT value FROM server_settings WHERE key = 'vapid_private_key'",
        [],
        |row| row.get(0),
    )?;
    let admin_email = db.query_row(
        "SELECT email FROM users
         WHERE role = 'admin' AND deleted_at IS NULL
         ORDER BY id
         LIMIT 1",
        [],
        |row| row.get(0),
    )?;
    Ok(WebPushConfig {
        private_key,
        admin_email,
    })
}

fn seed_standard_emojis(db: &Connection) -> rusqlite::Result<()> {
    let mut statement =
        db.prepare("INSERT OR IGNORE INTO emojis (name, unicode) VALUES (?1, ?2)")?;
    for emoji in emojis::iter() {
        if let Some(name) = emoji.shortcode() {
            statement.execute(params![name, emoji.as_str()])?;
        }
    }
    // The emojis crate has no entries for the regional indicator letters, since Unicode only
    // recommends them in flag pairs. Seed them separately so people can spell with reactions.
    for letter in 'a'..='z' {
        let indicator = char::from_u32(0x1F1E6 + (letter as u32 - 'a' as u32))
            .expect("regional indicators are valid chars");
        statement.execute(params![
            format!("regional_indicator_{letter}"),
            indicator.to_string()
        ])?;
    }
    Ok(())
}

pub fn find_user_by_email(db: &Connection, email: &str) -> rusqlite::Result<Option<User>> {
    db.query_row(
        "SELECT id, name, username, password_hash, picture, role, email
         FROM users WHERE email = ?1 AND deleted_at IS NULL",
        [email],
        |row| {
            Ok(User {
                id: row.get(0)?,
                name: row.get(1)?,
                username: row.get(2)?,
                password_hash: row.get(3)?,
                picture: row.get(4)?,
                role: row.get(5)?,
                email: row.get(6)?,
            })
        },
    )
    .optional()
}

pub fn find_user_by_login(db: &Connection, login: &str) -> rusqlite::Result<Option<User>> {
    db.query_row(
        "SELECT id, name, username, password_hash, picture, role, email
         FROM users
         WHERE (email = ?1 OR username = ?1) AND deleted_at IS NULL",
        [login],
        |row| {
            Ok(User {
                id: row.get(0)?,
                name: row.get(1)?,
                username: row.get(2)?,
                password_hash: row.get(3)?,
                picture: row.get(4)?,
                role: row.get(5)?,
                email: row.get(6)?,
            })
        },
    )
    .optional()
}

pub fn username_taken(
    db: &Connection,
    username: &str,
    except_user: Option<i64>,
) -> rusqlite::Result<bool> {
    db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM users
            WHERE username = ?1 AND (?2 IS NULL OR id != ?2)
         )",
        params![username, except_user],
        |row| row.get(0),
    )
}

pub fn create_invite(db: &Connection, user_id: i64) -> rusqlite::Result<String> {
    let code = format!("{:032x}", rand::random::<u128>());
    db.execute(
        "INSERT INTO invites (code, created_by, expires_at)
         SELECT ?1, id, datetime('now', '+7 days')
         FROM users
         WHERE id = ?2 AND deleted_at IS NULL AND role IN ('admin', 'standard')",
        params![code, user_id],
    )?;
    Ok(code)
}

pub fn find_active_invite(db: &Connection, code: &str) -> rusqlite::Result<Option<Invite>> {
    db.query_row(
        "SELECT invites.code, users.name
         FROM invites
         JOIN users ON users.id = invites.created_by
         WHERE invites.code = ?1
           AND invites.used_at IS NULL
           AND invites.expires_at > datetime('now')
           AND users.deleted_at IS NULL
           AND users.role IN ('admin', 'standard')",
        [code],
        |row| {
            Ok(Invite {
                code: row.get(0)?,
                inviter_name: row.get(1)?,
            })
        },
    )
    .optional()
}

pub fn register_from_invite(
    db: &Connection,
    code: &str,
    name: &str,
    username: &str,
    email: &str,
    password_hash: &str,
) -> rusqlite::Result<Option<(i64, i64)>> {
    let tx = db.unchecked_transaction()?;
    let valid = db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM invites
            JOIN users ON users.id = invites.created_by
            WHERE invites.code = ?1
              AND invites.used_at IS NULL
              AND invites.expires_at > datetime('now')
              AND users.deleted_at IS NULL
              AND users.role IN ('admin', 'standard')
        )",
        [code],
        |row| row.get::<_, bool>(0),
    )?;
    if !valid {
        return Ok(None);
    }
    db.execute(
        "INSERT INTO users (name, username, email, password_hash, role)
         VALUES (?1, ?2, ?3, ?4, 'standard')",
        params![name, username, email, password_hash],
    )?;
    let id = db.last_insert_rowid();
    let message_id = insert_system_message(db, &format!("{name} joined the server. Welcome!"))?;
    db.execute(
        "UPDATE invites SET used_at = CURRENT_TIMESTAMP, used_by = ?1
         WHERE code = ?2 AND used_at IS NULL AND expires_at > datetime('now')",
        params![id, code],
    )?;
    tx.commit()?;
    Ok(Some((id, message_id)))
}

fn insert_system_message(db: &Connection, content: &str) -> rusqlite::Result<i64> {
    db.execute(
        "INSERT INTO messages (thread_id, user_id, content) VALUES (1, 1, ?1)",
        [content],
    )?;
    let id = db.last_insert_rowid();
    db.execute("UPDATE threads SET last_message_id = ?1 WHERE id = 1", [id])?;
    Ok(id)
}

pub fn update_user_profile(
    db: &Connection,
    user_id: i64,
    name: &str,
    username: &str,
    picture: Option<&str>,
) -> rusqlite::Result<()> {
    if let Some(picture) = picture {
        db.execute(
            "UPDATE users SET name = ?1, username = ?2, picture = ?3 WHERE id = ?4",
            params![name, username, picture, user_id],
        )?;
    } else {
        db.execute(
            "UPDATE users SET name = ?1, username = ?2 WHERE id = ?3",
            params![name, username, user_id],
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
        "SELECT users.id, users.name, users.username, users.password_hash, users.picture, users.role, users.email
         FROM sessions
         JOIN users ON users.id = sessions.user_id
         WHERE sessions.id = ?1
           AND sessions.expires_at > datetime('now')
           AND users.deleted_at IS NULL",
        [session_id],
        |row| {
            Ok(User {
                id: row.get(0)?,
                name: row.get(1)?,
                username: row.get(2)?,
                password_hash: row.get(3)?,
                picture: row.get(4)?,
                role: row.get(5)?,
                email: row.get(6)?,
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

pub fn save_push_subscription(
    db: &Connection,
    user_id: i64,
    endpoint: &str,
    subscription: &str,
) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO push_subscriptions (user_id, endpoint, subscription)
         VALUES (?1, ?2, ?3)
         ON CONFLICT(endpoint) DO UPDATE
         SET user_id = excluded.user_id, subscription = excluded.subscription",
        params![user_id, endpoint, subscription],
    )?;
    Ok(())
}

pub fn delete_push_subscription(
    db: &Connection,
    user_id: i64,
    endpoint: &str,
) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM push_subscriptions WHERE user_id = ?1 AND endpoint = ?2",
        params![user_id, endpoint],
    )?;
    Ok(())
}

pub fn load_push_subscriptions(db: &Connection, user_ids: &[i64]) -> rusqlite::Result<Vec<String>> {
    if user_ids.is_empty() {
        return Ok(Vec::new());
    }
    let placeholders = std::iter::repeat_n("?", user_ids.len())
        .collect::<Vec<_>>()
        .join(",");
    let mut statement = db.prepare(&format!(
        "SELECT subscription FROM push_subscriptions WHERE user_id IN ({placeholders})"
    ))?;
    statement
        .query_map(rusqlite::params_from_iter(user_ids), |row| row.get(0))?
        .collect()
}

pub fn mentioned_user_ids(
    db: &Connection,
    content: &str,
    thread_id: i64,
    author_id: i64,
) -> rusqlite::Result<Vec<i64>> {
    let mut statement = db.prepare(
        "SELECT users.id, users.username
         FROM users
         WHERE users.id != 1
           AND users.id != ?2
           AND users.deleted_at IS NULL
           AND NOT EXISTS (
             SELECT 1 FROM mutes
             WHERE mutes.user_id = users.id AND mutes.thread_id = ?1
           )",
    )?;
    let content = content.to_lowercase();
    statement
        .query_map(params![thread_id, author_id], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .filter_map(|result| match result {
            Ok((id, username)) if content.contains(&format!("@{}", username.to_lowercase())) => {
                Some(Ok(id))
            }
            Ok(_) => None,
            Err(error) => Some(Err(error)),
        })
        .collect()
}

pub fn load_threads(db: &Connection, user_id: i64) -> rusqlite::Result<Vec<Thread>> {
    load_threads_filtered(db, user_id, None)
}

pub fn load_thread_activity(
    db: &Connection,
    user_id: i64,
    thread_id: i64,
) -> rusqlite::Result<Option<Thread>> {
    Ok(load_threads_filtered(db, user_id, Some(thread_id))?
        .into_iter()
        .next())
}

fn load_threads_filtered(
    db: &Connection,
    user_id: i64,
    thread_id: Option<i64>,
) -> rusqlite::Result<Vec<Thread>> {
    let mut statement = db.prepare(
        "SELECT threads.id, threads.name, threads.parent_id,
                EXISTS(
                    SELECT 1 FROM mutes
                    WHERE mutes.user_id = ?1 AND mutes.thread_id = threads.id
                ),
                NOT EXISTS (
                    SELECT 1 FROM mutes
                    WHERE mutes.user_id = ?1 AND mutes.thread_id = threads.id
                )
                AND COALESCE(threads.last_message_id, 0) >
                    COALESCE((
                        SELECT message_id FROM last_seen
                        WHERE last_seen.user_id = ?1
                          AND last_seen.thread_id = threads.id
                    ), 0)
                AND EXISTS (
                    SELECT 1 FROM messages
                    WHERE messages.thread_id = threads.id
                      AND messages.deleted_at IS NULL
                      AND messages.user_id != ?1
                      AND messages.id > COALESCE((
                        SELECT message_id FROM last_seen
                        WHERE last_seen.user_id = ?1
                          AND last_seen.thread_id = threads.id
                      ), 0)
                ),
                (SELECT COUNT(*) FROM messages
                 WHERE messages.thread_id = threads.id
                   AND messages.deleted_at IS NULL
                   AND messages.user_id != ?1
                   AND messages.id > COALESCE((
                        SELECT message_id FROM last_seen
                        WHERE last_seen.user_id = ?1
                          AND last_seen.thread_id = threads.id
                   ), 0)),
                COALESCE((
                    SELECT tagged FROM last_seen
                    WHERE last_seen.user_id = ?1
                      AND last_seen.thread_id = threads.id
                ), 0),
                threads.archived,
                COALESCE(threads.last_message_id, 0)
         FROM threads
         WHERE (?2 IS NULL OR threads.id = ?2)
         ORDER BY threads.id",
    )?;
    let rows = statement.query_map(params![user_id, thread_id], |row| {
        Ok(Thread {
            id: row.get(0)?,
            name: row.get(1)?,
            parent_id: row.get(2)?,
            muted: row.get(3)?,
            unread: row.get(4)?,
            unread_count: row.get(5)?,
            tagged: row.get(6)?,
            archived: row.get(7)?,
            last_message_id: row.get(8)?,
        })
    })?;
    let threads = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    Ok(order_threads(threads))
}

pub fn load_archived_threads(
    db: &Connection,
    user_id: i64,
    offset: i64,
    limit: i64,
) -> rusqlite::Result<Vec<Thread>> {
    let mut statement = db.prepare(
        "SELECT threads.id, threads.name, threads.parent_id,
                EXISTS(
                    SELECT 1 FROM mutes
                    WHERE mutes.user_id = ?1 AND mutes.thread_id = threads.id
                ),
                0, 0, 0, threads.archived,
                COALESCE(threads.last_message_id, 0)
         FROM threads
         WHERE threads.archived = 1
         ORDER BY COALESCE(threads.last_message_id, 0) DESC, threads.id DESC
         LIMIT ?2 OFFSET ?3",
    )?;
    let rows = statement.query_map(params![user_id, limit, offset], |row| {
        Ok(Thread {
            id: row.get(0)?,
            name: row.get(1)?,
            parent_id: row.get(2)?,
            muted: row.get(3)?,
            unread: row.get(4)?,
            unread_count: row.get(5)?,
            tagged: row.get(6)?,
            archived: row.get(7)?,
            last_message_id: row.get(8)?,
        })
    })?;
    rows.collect()
}

fn order_threads(threads: Vec<Thread>) -> Vec<Thread> {
    fn visit(
        thread_id: i64,
        threads: &[Thread],
        visited: &mut std::collections::HashSet<i64>,
        output: &mut Vec<Thread>,
    ) {
        if !visited.insert(thread_id) {
            return;
        }
        if let Some(thread) = threads.iter().find(|item| item.id == thread_id) {
            output.push(thread.clone());
            for child in threads
                .iter()
                .filter(|item| item.parent_id == Some(thread_id))
            {
                visit(child.id, threads, visited, output);
            }
        }
    }

    let mut output = Vec::with_capacity(threads.len());
    let mut visited = std::collections::HashSet::new();
    for thread in threads.iter().filter(|item| item.parent_id.is_none()) {
        visit(thread.id, &threads, &mut visited, &mut output);
    }
    for thread in &threads {
        visit(thread.id, &threads, &mut visited, &mut output);
    }
    output
}

pub fn find_thread(db: &Connection, thread_id: i64) -> rusqlite::Result<Option<Thread>> {
    db.query_row(
        "SELECT id, name, parent_id, 0, 0, 0, 0, archived, COALESCE(last_message_id, 0)
         FROM threads WHERE id = ?1",
        [thread_id],
        |row| {
            Ok(Thread {
                id: row.get(0)?,
                name: row.get(1)?,
                parent_id: row.get(2)?,
                unread: row.get(3)?,
                unread_count: row.get(4)?,
                muted: row.get(5)?,
                tagged: row.get(6)?,
                archived: row.get(7)?,
                last_message_id: row.get(8)?,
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

pub fn rename_thread(db: &Connection, thread_id: i64, name: &str) -> rusqlite::Result<bool> {
    Ok(db.execute(
        "UPDATE threads SET name = ?1 WHERE id = ?2",
        params![name, thread_id],
    )? == 1)
}

pub fn load_messages(
    db: &Connection,
    user_id: i64,
    thread_id: i64,
    before: Option<i64>,
    limit: i64,
) -> rusqlite::Result<Vec<Message>> {
    if let Some(anchor) = before {
        let earlier =
            load_messages_before(db, user_id, thread_id, anchor.saturating_add(1), limit)?;
        let later = load_messages_after(db, user_id, thread_id, anchor, limit)?;
        let total = limit.max(0) as usize;
        let half = total / 2;
        let mut earlier_count = half.min(earlier.len());
        let mut later_count = half.min(later.len());
        let remaining = total.saturating_sub(earlier_count + later_count);
        let extra_earlier = remaining.min(earlier.len().saturating_sub(earlier_count));
        earlier_count += extra_earlier;
        later_count += remaining
            .saturating_sub(extra_earlier)
            .min(later.len().saturating_sub(later_count));
        let mut messages = earlier[earlier.len().saturating_sub(earlier_count)..].to_vec();
        messages.extend(later.into_iter().take(later_count));
        return Ok(messages);
    }
    let mut statement = db.prepare(
        "SELECT messages.id, messages.user_id, COALESCE(users.name, 'System'),
                users.picture,
                messages.created_at, messages.content, messages.attachments,
                COALESCE((
                    SELECT json_group_array(json_object(
                        'emoji_id', emojis.id,
                        'name', emojis.name,
                        'unicode', emojis.unicode,
                        'filename', emojis.filename,
                        'count', reaction_counts.count,
                        'reactors', (
                            SELECT json_group_array(json_object(
                                'id', users.id,
                                'name', users.name,
                                'picture', users.picture
                            ))
                            FROM reactions AS reactor_reactions
                            JOIN users ON users.id = reactor_reactions.user_id
                            WHERE reactor_reactions.message_id = messages.id
                              AND reactor_reactions.emoji_id = reaction_counts.emoji_id
                        ),
                        'mine', CASE WHEN EXISTS(
                            SELECT 1 FROM reactions AS mine_reactions
                            WHERE mine_reactions.message_id = messages.id
                              AND mine_reactions.emoji_id = reaction_counts.emoji_id
                              AND mine_reactions.user_id = ?4
                        ) THEN json('true') ELSE json('false') END
                    ))
                    FROM (
                        SELECT emoji_id, COUNT(*) AS count
                        FROM reactions
                        WHERE message_id = messages.id
                        GROUP BY emoji_id
                    ) AS reaction_counts
                    JOIN emojis ON emojis.id = reaction_counts.emoji_id
                ), '[]')
         FROM messages
         LEFT JOIN users ON users.id = messages.user_id
         WHERE messages.thread_id = ?1 AND messages.deleted_at IS NULL
         ORDER BY messages.id DESC
         LIMIT ?3",
    )?;
    let rows = statement.query_map(params![thread_id, before, limit, user_id], |row| {
        let attachments: String = row.get(6)?;
        let reactions: String = row.get(7)?;
        Ok(Message {
            id: row.get(0)?,
            author_id: row.get(1)?,
            author_name: row.get(2)?,
            author_picture: row.get(3)?,
            created_at: row.get(4)?,
            content: row.get(5)?,
            attachments: serde_json::from_str(&attachments).unwrap_or_default(),
            reactions: serde_json::from_str(&reactions).unwrap_or_default(),
        })
    })?;
    let mut messages = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    messages.sort_by_key(|message| message.id);
    Ok(messages)
}

pub fn load_messages_before(
    db: &Connection,
    user_id: i64,
    thread_id: i64,
    before: i64,
    limit: i64,
) -> rusqlite::Result<Vec<Message>> {
    let mut statement = db.prepare(
        "SELECT messages.id, messages.user_id, COALESCE(users.name, 'System'),
                users.picture,
                messages.created_at, messages.content, messages.attachments,
                COALESCE((
                    SELECT json_group_array(json_object(
                        'emoji_id', emojis.id,
                        'name', emojis.name,
                        'unicode', emojis.unicode,
                        'filename', emojis.filename,
                        'count', reaction_counts.count,
                        'reactors', (
                            SELECT json_group_array(json_object(
                                'id', users.id,
                                'name', users.name,
                                'picture', users.picture
                            ))
                            FROM reactions AS reactor_reactions
                            JOIN users ON users.id = reactor_reactions.user_id
                            WHERE reactor_reactions.message_id = messages.id
                              AND reactor_reactions.emoji_id = reaction_counts.emoji_id
                        ),
                        'mine', CASE WHEN EXISTS(
                            SELECT 1 FROM reactions AS mine_reactions
                            WHERE mine_reactions.message_id = messages.id
                              AND mine_reactions.emoji_id = reaction_counts.emoji_id
                              AND mine_reactions.user_id = ?4
                        ) THEN json('true') ELSE json('false') END
                    ))
                    FROM (
                        SELECT emoji_id, COUNT(*) AS count
                        FROM reactions
                        WHERE message_id = messages.id
                        GROUP BY emoji_id
                    ) AS reaction_counts
                    JOIN emojis ON emojis.id = reaction_counts.emoji_id
                ), '[]')
         FROM messages
         LEFT JOIN users ON users.id = messages.user_id
         WHERE messages.thread_id = ?1 AND messages.id < ?2 AND messages.deleted_at IS NULL
         ORDER BY messages.id DESC
         LIMIT ?3",
    )?;
    let rows = statement.query_map(params![thread_id, before, limit, user_id], |row| {
        let attachments: String = row.get(6)?;
        let reactions: String = row.get(7)?;
        Ok(Message {
            id: row.get(0)?,
            author_id: row.get(1)?,
            author_name: row.get(2)?,
            author_picture: row.get(3)?,
            created_at: row.get(4)?,
            content: row.get(5)?,
            attachments: serde_json::from_str(&attachments).unwrap_or_default(),
            reactions: serde_json::from_str(&reactions).unwrap_or_default(),
        })
    })?;
    let mut messages = rows.collect::<rusqlite::Result<Vec<_>>>()?;
    messages.reverse();
    Ok(messages)
}

pub fn load_messages_after(
    db: &Connection,
    user_id: i64,
    thread_id: i64,
    after: i64,
    limit: i64,
) -> rusqlite::Result<Vec<Message>> {
    let mut messages = load_messages_for_range(
        db,
        user_id,
        thread_id,
        "messages.id > ?2",
        "messages.id ASC",
        after,
        limit,
    )?;
    messages.sort_by_key(|message| message.id);
    Ok(messages)
}

pub fn find_message_on_date(
    db: &Connection,
    thread_id: i64,
    date: &str,
) -> rusqlite::Result<Option<i64>> {
    db.query_row(
        "SELECT id FROM messages
         WHERE thread_id = ?1 AND created_at >= date(?2) AND deleted_at IS NULL
         ORDER BY id ASC
         LIMIT 1",
        params![thread_id, date],
        |row| row.get(0),
    )
    .optional()
}

fn load_messages_for_range(
    db: &Connection,
    user_id: i64,
    thread_id: i64,
    predicate: &str,
    ordering: &str,
    cursor: i64,
    limit: i64,
) -> rusqlite::Result<Vec<Message>> {
    let sql = format!(
        "SELECT messages.id, messages.user_id,
                COALESCE(users.name, 'System'),
                users.picture, messages.created_at, messages.content, messages.attachments,
                COALESCE((
                    SELECT json_group_array(json_object(
                        'emoji_id', emojis.id, 'name', emojis.name,
                        'unicode', emojis.unicode, 'filename', emojis.filename,
                        'count', reaction_counts.count,
                        'reactors', (
                            SELECT json_group_array(json_object('id', users.id, 'name', users.name, 'picture', users.picture))
                            FROM reactions AS reactor_reactions
                            JOIN users ON users.id = reactor_reactions.user_id
                            WHERE reactor_reactions.message_id = messages.id
                              AND reactor_reactions.emoji_id = reaction_counts.emoji_id
                        ),
                        'mine', CASE WHEN EXISTS(
                            SELECT 1 FROM reactions AS mine_reactions
                            WHERE mine_reactions.message_id = messages.id
                              AND mine_reactions.emoji_id = reaction_counts.emoji_id
                              AND mine_reactions.user_id = ?4
                        ) THEN json('true') ELSE json('false') END
                    ))
                    FROM (
                        SELECT emoji_id, COUNT(*) AS count FROM reactions
                        WHERE message_id = messages.id GROUP BY emoji_id
                    ) AS reaction_counts
                    JOIN emojis ON emojis.id = reaction_counts.emoji_id
                ), '[]')
         FROM messages
         LEFT JOIN users ON users.id = messages.user_id
         WHERE messages.thread_id = ?1 AND messages.deleted_at IS NULL AND {predicate}
         ORDER BY {ordering}
         LIMIT ?3"
    );
    let mut statement = db.prepare(&sql)?;
    let rows = statement.query_map(params![thread_id, cursor, limit, user_id], |row| {
        let attachments: String = row.get(6)?;
        let reactions: String = row.get(7)?;
        Ok(Message {
            id: row.get(0)?,
            author_id: row.get(1)?,
            author_name: row.get(2)?,
            author_picture: row.get(3)?,
            created_at: row.get(4)?,
            content: row.get(5)?,
            attachments: serde_json::from_str(&attachments).unwrap_or_default(),
            reactions: serde_json::from_str(&reactions).unwrap_or_default(),
        })
    })?;
    rows.collect()
}

pub fn load_message(
    db: &Connection,
    user_id: i64,
    message_id: i64,
) -> rusqlite::Result<Option<Message>> {
    db.query_row(
        "SELECT messages.id, messages.user_id, COALESCE(users.name, 'System'),
                users.picture,
                messages.created_at, messages.content, messages.attachments,
                COALESCE((
                    SELECT json_group_array(json_object(
                        'emoji_id', emojis.id,
                        'name', emojis.name,
                        'unicode', emojis.unicode,
                        'filename', emojis.filename,
                        'count', reaction_counts.count,
                        'reactors', (
                            SELECT json_group_array(json_object(
                                'id', users.id,
                                'name', users.name,
                                'picture', users.picture
                            ))
                            FROM reactions AS reactor_reactions
                            JOIN users ON users.id = reactor_reactions.user_id
                            WHERE reactor_reactions.message_id = messages.id
                              AND reactor_reactions.emoji_id = reaction_counts.emoji_id
                        ),
                        'mine', CASE WHEN EXISTS(
                            SELECT 1 FROM reactions AS mine_reactions
                            WHERE mine_reactions.message_id = messages.id
                              AND mine_reactions.emoji_id = reaction_counts.emoji_id
                              AND mine_reactions.user_id = ?2
                        ) THEN json('true') ELSE json('false') END
                    ))
                    FROM (
                        SELECT emoji_id, COUNT(*) AS count
                        FROM reactions
                        WHERE message_id = messages.id
                        GROUP BY emoji_id
                    ) AS reaction_counts
                    JOIN emojis ON emojis.id = reaction_counts.emoji_id
                ), '[]')
         FROM messages
         LEFT JOIN users ON users.id = messages.user_id
         WHERE messages.id = ?1 AND messages.deleted_at IS NULL",
        params![message_id, user_id],
        |row| {
            let attachments: String = row.get(6)?;
            let reactions: String = row.get(7)?;
            Ok(Message {
                id: row.get(0)?,
                author_id: row.get(1)?,
                author_name: row.get(2)?,
                author_picture: row.get(3)?,
                created_at: row.get(4)?,
                content: row.get(5)?,
                attachments: serde_json::from_str(&attachments).unwrap_or_default(),
                reactions: serde_json::from_str(&reactions).unwrap_or_default(),
            })
        },
    )
    .optional()
}

pub fn message_thread_id(db: &Connection, message_id: i64) -> rusqlite::Result<Option<i64>> {
    db.query_row(
        "SELECT thread_id FROM messages WHERE id = ?1 AND deleted_at IS NULL",
        [message_id],
        |row| row.get(0),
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

    let mut statement = db.prepare("SELECT id, username FROM users WHERE id != 1")?;
    let users = statement
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let content = content.to_lowercase();
    for (user_id, username) in users {
        if content.contains(&format!("@{}", username.to_lowercase())) {
            db.execute(
                "INSERT INTO last_seen (user_id, thread_id, message_id, tagged)
                 VALUES (?1, ?2, NULL, 1)
                 ON CONFLICT(user_id, thread_id)
                 DO UPDATE SET tagged = 1",
                params![user_id, thread_id],
            )?;
        }
    }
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
    let transaction = db.unchecked_transaction()?;
    transaction.execute(
        "UPDATE threads
         SET last_message_id = (
             SELECT MAX(id) FROM messages
             WHERE messages.thread_id = threads.id AND id != ?1 AND deleted_at IS NULL
         )
         WHERE last_message_id = ?1",
        [message_id],
    )?;
    transaction.execute(
        "UPDATE last_seen
         SET message_id = (
             SELECT MAX(id) FROM messages
             WHERE messages.thread_id = last_seen.thread_id AND id < ?1 AND deleted_at IS NULL
         )
         WHERE message_id = ?1",
        [message_id],
    )?;
    transaction.execute("DELETE FROM messages WHERE id = ?1", [message_id])?;
    transaction.commit()
}

pub fn restore_message(db: &Connection, message_id: i64) -> rusqlite::Result<bool> {
    let restored = db.execute(
        "UPDATE messages SET deleted_at = NULL WHERE id = ?1",
        [message_id],
    )? == 1;
    if restored {
        db.execute(
            "UPDATE threads
             SET last_message_id = (
                 SELECT MAX(id) FROM messages
                 WHERE thread_id = threads.id AND deleted_at IS NULL
             )
             WHERE id = (SELECT thread_id FROM messages WHERE id = ?1)",
            [message_id],
        )?;
    }
    Ok(restored)
}

pub fn update_message(db: &Connection, message_id: i64, content: &str) -> rusqlite::Result<()> {
    db.execute(
        "UPDATE messages SET content = ?1 WHERE id = ?2",
        params![content, message_id],
    )?;
    Ok(())
}

pub fn delete_message_for_user(
    db: &Connection,
    message_id: i64,
    user_id: i64,
    admin: bool,
) -> rusqlite::Result<bool> {
    let allowed = db.query_row(
        "SELECT EXISTS(
             SELECT 1 FROM messages
             WHERE id = ?1 AND deleted_at IS NULL AND (?2 OR user_id = ?3)
         )",
        params![message_id, admin, user_id],
        |row| row.get::<_, bool>(0),
    )?;
    if !allowed {
        return Ok(false);
    }
    db.execute(
        "UPDATE threads
         SET last_message_id = (
             SELECT MAX(id) FROM messages
             WHERE thread_id = threads.id AND id != ?1 AND deleted_at IS NULL
         )
         WHERE last_message_id = ?1",
        [message_id],
    )?;
    let deleted = db.execute(
        "UPDATE messages SET deleted_at = CURRENT_TIMESTAMP
         WHERE id = ?1 AND (?2 OR user_id = ?3) AND deleted_at IS NULL",
        params![message_id, admin, user_id],
    )?;
    Ok(deleted == 1)
}

pub fn mark_seen(
    db: &Connection,
    user_id: i64,
    thread_id: i64,
    message_id: i64,
) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO last_seen (user_id, thread_id, message_id, tagged)
         VALUES (?1, ?2, ?3, 0)
         ON CONFLICT(user_id, thread_id)
         DO UPDATE SET message_id = MAX(COALESCE(message_id, 0), excluded.message_id),
                       tagged = 0",
        params![user_id, thread_id, message_id],
    )?;
    Ok(())
}

pub fn last_seen_message_id(
    db: &Connection,
    user_id: i64,
    thread_id: i64,
) -> rusqlite::Result<i64> {
    db.query_row(
        "SELECT COALESCE(message_id, 0) FROM last_seen
         WHERE user_id = ?1 AND thread_id = ?2",
        params![user_id, thread_id],
        |row| row.get(0),
    )
    .optional()
    .map(|value| value.unwrap_or(0))
}

pub fn mark_all_seen(db: &Connection, user_id: i64) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO last_seen (user_id, thread_id, message_id, tagged)
         SELECT ?1, threads.id, COALESCE(threads.last_message_id, 0), 0
         FROM threads
         WHERE threads.last_message_id IS NOT NULL
         ON CONFLICT(user_id, thread_id)
         DO UPDATE SET message_id = MAX(COALESCE(message_id, 0), excluded.message_id),
                       tagged = 0",
        [user_id],
    )?;
    Ok(())
}

pub fn toggle_mute(db: &Connection, user_id: i64, thread_id: i64) -> rusqlite::Result<bool> {
    let deleted = db.execute(
        "DELETE FROM mutes WHERE user_id = ?1 AND thread_id = ?2",
        params![user_id, thread_id],
    )?;
    if deleted == 1 {
        return Ok(false);
    }

    db.execute(
        "INSERT INTO mutes (user_id, thread_id) VALUES (?1, ?2)",
        params![user_id, thread_id],
    )?;
    Ok(true)
}

pub fn toggle_archive(db: &Connection, thread_id: i64) -> rusqlite::Result<bool> {
    let archived = db.query_row(
        "SELECT archived FROM threads WHERE id = ?1",
        [thread_id],
        |row| row.get::<_, bool>(0),
    )?;
    db.execute(
        "WITH RECURSIVE descendants(id) AS (
             SELECT id FROM threads WHERE id = ?2
             UNION ALL
             SELECT threads.id FROM threads
             JOIN descendants ON threads.parent_id = descendants.id
         )
         UPDATE threads SET archived = ?1
         WHERE id IN (SELECT id FROM descendants)",
        params![!archived, thread_id],
    )?;
    Ok(!archived)
}

pub fn load_users(db: &Connection) -> rusqlite::Result<Vec<User>> {
    let mut statement = db.prepare(
        "SELECT id, name, username, password_hash, picture, role, email
         FROM users WHERE id != 1 AND deleted_at IS NULL
         ORDER BY CASE role WHEN 'admin' THEN 0 WHEN 'standard' THEN 1 ELSE 2 END, name COLLATE NOCASE, id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(User {
            id: row.get(0)?,
            name: row.get(1)?,
            username: row.get(2)?,
            password_hash: row.get(3)?,
            picture: row.get(4)?,
            role: row.get(5)?,
            email: row.get(6)?,
        })
    })?;
    rows.collect()
}

pub fn kick_user(db: &Connection, admin_id: i64, target_id: i64) -> rusqlite::Result<bool> {
    let admin = db.query_row(
        "SELECT role = 'admin' FROM users WHERE id = ?1",
        [admin_id],
        |row| row.get::<_, bool>(0),
    )?;
    if !admin || admin_id == target_id {
        return Ok(false);
    }

    Ok(db.execute(
        "UPDATE users SET deleted_at = CURRENT_TIMESTAMP WHERE id = ?1 AND id != 1",
        [target_id],
    )? == 1)
}

pub fn restore_user(db: &Connection, user_id: i64) -> rusqlite::Result<bool> {
    Ok(db.execute(
        "UPDATE users SET deleted_at = NULL WHERE id = ?1 AND id != 1",
        [user_id],
    )? == 1)
}

pub fn restore_thread(db: &Connection, thread_id: i64) -> rusqlite::Result<bool> {
    Ok(db.execute(
        "WITH RECURSIVE descendants(id) AS (
             SELECT id FROM threads WHERE id = ?1
             UNION ALL
             SELECT threads.id FROM threads
             JOIN descendants ON threads.parent_id = descendants.id
         )
         UPDATE threads SET archived = 0
         WHERE id IN (SELECT id FROM descendants)",
        [thread_id],
    )? > 0)
}

pub fn set_user_role(
    db: &Connection,
    admin_id: i64,
    target_id: i64,
    role: &str,
) -> rusqlite::Result<bool> {
    if role != "standard" && role != "admin" {
        return Ok(false);
    }
    let admin = db.query_row(
        "SELECT role = 'admin' FROM users WHERE id = ?1",
        [admin_id],
        |row| row.get::<_, bool>(0),
    )?;
    if !admin || admin_id == target_id {
        return Ok(false);
    }
    Ok(db.execute(
        "UPDATE users SET role = ?1 WHERE id = ?2",
        params![role, target_id],
    )? == 1)
}

pub fn load_emojis(db: &Connection) -> rusqlite::Result<Vec<Emoji>> {
    let mut statement = db.prepare("SELECT id, name, unicode, filename FROM emojis ORDER BY id")?;
    let rows = statement.query_map([], |row| {
        Ok(Emoji {
            id: row.get(0)?,
            name: row.get(1)?,
            unicode: row.get(2)?,
            filename: row.get(3)?,
        })
    })?;
    rows.collect()
}

pub fn load_custom_emojis(db: &Connection) -> rusqlite::Result<Vec<Emoji>> {
    let mut statement = db.prepare(
        "SELECT id, name, unicode, filename
         FROM emojis WHERE filename IS NOT NULL ORDER BY name",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(Emoji {
            id: row.get(0)?,
            name: row.get(1)?,
            unicode: row.get(2)?,
            filename: row.get(3)?,
        })
    })?;
    rows.collect()
}

pub fn create_custom_emoji(db: &Connection, name: &str, filename: &str) -> rusqlite::Result<i64> {
    db.execute(
        "INSERT INTO emojis (name, filename) VALUES (?1, ?2)",
        params![name, filename],
    )?;
    Ok(db.last_insert_rowid())
}

pub fn toggle_reaction(
    db: &Connection,
    message_id: i64,
    user_id: i64,
    emoji_id: i64,
) -> rusqlite::Result<bool> {
    let deleted = db.execute(
        "DELETE FROM reactions
         WHERE message_id = ?1 AND user_id = ?2 AND emoji_id = ?3",
        params![message_id, user_id, emoji_id],
    )?;
    if deleted == 1 {
        return Ok(false);
    }
    db.execute(
        "INSERT INTO reactions (message_id, user_id, emoji_id)
         VALUES (?1, ?2, ?3)",
        params![message_id, user_id, emoji_id],
    )?;
    Ok(true)
}

pub fn remove_reaction(
    db: &Connection,
    message_id: i64,
    user_id: i64,
    emoji_id: i64,
) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM reactions WHERE message_id = ?1 AND user_id = ?2 AND emoji_id = ?3",
        params![message_id, user_id, emoji_id],
    )?;
    Ok(())
}

pub fn delete_custom_emoji(db: &Connection, emoji_id: i64) -> rusqlite::Result<Option<String>> {
    let filename = db
        .query_row(
            "SELECT filename FROM emojis WHERE id = ?1 AND filename IS NOT NULL",
            [emoji_id],
            |row| row.get::<_, String>(0),
        )
        .optional()?;
    if filename.is_some() {
        db.execute("DELETE FROM emojis WHERE id = ?1", [emoji_id])?;
    }
    Ok(filename)
}

pub fn load_reaction_leaderboard(db: &Connection) -> rusqlite::Result<Vec<(Emoji, i64)>> {
    let mut statement = db.prepare(
        "SELECT emojis.id, emojis.name, emojis.unicode, emojis.filename,
                COUNT(reactions.message_id) AS uses
         FROM emojis
         JOIN reactions ON reactions.emoji_id = emojis.id
         JOIN messages ON messages.id = reactions.message_id
           AND messages.created_at >= datetime('now', '-1 month')
           AND messages.deleted_at IS NULL
         GROUP BY emojis.id
         ORDER BY uses DESC, emojis.name
         LIMIT 100",
    )?;
    let rows = statement.query_map([], |row| {
        Ok((
            Emoji {
                id: row.get(0)?,
                name: row.get(1)?,
                unicode: row.get(2)?,
                filename: row.get(3)?,
            },
            row.get(4)?,
        ))
    })?;
    rows.collect()
}

pub fn seed_test_database(db: &Connection) -> rusqlite::Result<()> {
    let users = [
        ("Admin Sparrow", "admin.sparrow@example.test", "admin"),
        ("Blue Jay", "blue.jay@example.test", "standard"),
        ("Robin Redbreast", "robin@example.test", "standard"),
        ("Finch", "finch@example.test", "standard"),
        ("Mourning Dove", "dove@example.test", "standard"),
        ("Nuthatch", "nuthatch@example.test", "standard"),
        ("Chickadee", "chickadee@example.test", "standard"),
        ("Cardinal", "cardinal@example.test", "standard"),
        ("Goldfinch", "goldfinch@example.test", "standard"),
        ("Kingfisher", "kingfisher@example.test", "standard"),
        ("Swift", "swift@example.test", "standard"),
        ("Wren", "wren@example.test", "standard"),
        ("Owl", "owl@example.test", "standard"),
        ("Heron", "heron@example.test", "standard"),
        ("Pelican", "pelican@example.test", "standard"),
        ("Woodpecker", "woodpecker@example.test", "standard"),
        ("Magpie", "magpie@example.test", "standard"),
        ("Starling", "starling@example.test", "standard"),
        ("Puffin", "puffin@example.test", "standard"),
        ("Falcon", "falcon@example.test", "standard"),
    ];
    for (index, (name, email, role)) in users.into_iter().enumerate() {
        let password_hash = Argon2::default()
            .hash_password(b"test-password")
            .map_err(|_| rusqlite::Error::InvalidQuery)?
            .to_string();
        let username = name
            .chars()
            .filter(|character| character.is_ascii_alphanumeric())
            .collect::<String>()
            .to_lowercase();
        db.execute(
            "INSERT OR IGNORE INTO users (name, username, email, password_hash, role)
             VALUES (?1, ?2, ?3, ?4, ?5)",
            params![name, username, email, password_hash, role],
        )?;
        let picture = format!("https://i.pravatar.cc/128?img={}", index + 1);
        db.execute(
            "UPDATE users SET picture = ?1
             WHERE email = ?2 AND picture IS NULL",
            params![picture, email],
        )?;
    }

    let thread_names = [
        "Bird sightings",
        "Feeder reports",
        "Migration",
        "Nest cameras",
        "Photo share",
        "Song ID",
        "Garden plans",
        "Field trips",
        "Conservation",
        "Raptor watch",
        "Winter birds",
    ];
    for (index, name) in thread_names.into_iter().enumerate() {
        let id = index as i64 + 2;
        let parent_id = match index {
            0 | 4 | 8 => None,
            1..=3 => Some(2),
            5..=7 => Some(6),
            _ => Some(10),
        };
        db.execute(
            "INSERT OR IGNORE INTO threads (id, name, parent_id)
             VALUES (?1, ?2, ?3)",
            params![id, name, parent_id],
        )?;
    }

    let messages = [
        "A flock of finches just visited the feeder.",
        "Has anyone seen the kingfisher near the creek?",
        "The dawn chorus was especially loud today.",
        "I uploaded a photo from the north trail.",
        "The nest box has three new eggs.",
        "That call was a white-throat, not a sparrow.",
        "Migration seems early this year.",
        "Please keep cats indoors during nesting season.",
        "The red-tailed hawk is circling above the meadow.",
        "Sunflower seeds are nearly gone already.",
        "A puffin appeared on the coastal camera.",
        "I heard a wren under the garden bench.",
        "The owls were active just after midnight.",
        "Rain made the feeder quiet this morning.",
        "A cardinal pair is back at the hedge.",
        "![A bird at the feeder](https://images.unsplash.com/photo-1444464666168-49d633b86797?auto=format&fit=crop&w=800&q=80)",
        "I think I spotted a peregrine :rocket:",
        "**Heading**\n\nI can do markdown",
    ];
    let user_ids = db
        .prepare(
            "SELECT id FROM users
             WHERE id != 1
             ORDER BY id",
        )?
        .query_map([], |row| row.get::<_, i64>(0))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let existing = db.query_row(
        "SELECT COUNT(*) FROM messages WHERE content LIKE 'A flock of finches%'",
        [],
        |row| row.get::<_, i64>(0),
    )?;
    if existing == 0 && !user_ids.is_empty() {
        for thread_id in 2..=12 {
            for index in 0..2000 {
                let content = messages[(thread_id as usize + index) % messages.len()];
                let user_id = user_ids[(thread_id as usize + index) % user_ids.len()];
                let minutes_ago = (1999 - index as i64) * 263;
                let offset = format!("-{minutes_ago} minutes");
                db.execute(
                    "INSERT INTO messages
                     (thread_id, user_id, content, created_at)
                     VALUES (?1, ?2, ?3, datetime('now', ?4))",
                    params![thread_id, user_id, content, offset],
                )?;
            }
        }
        db.execute_batch(
            "INSERT OR IGNORE INTO reactions (message_id, user_id, emoji_id)
             SELECT messages.id, messages.user_id,
                    (SELECT id FROM emojis WHERE name = 'rocket')
             FROM messages
             WHERE messages.content LIKE '%:rocket:%';

             INSERT OR IGNORE INTO reactions (message_id, user_id, emoji_id)
             SELECT messages.id, messages.user_id,
                    (SELECT id FROM emojis WHERE name = 'bird')
             FROM messages
             WHERE messages.content LIKE '%bird%';
            ",
        )?;
        db.execute_batch(
            "UPDATE threads SET last_message_id = (
                SELECT MAX(id) FROM messages WHERE thread_id = threads.id AND deleted_at IS NULL
            );",
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn create_test_user(db: &Connection, name: &str, username: &str, email: &str) -> i64 {
        db.execute(
            "INSERT INTO users (name, username, email, password_hash, role)
             VALUES (?1, ?2, ?3, 'hash', 'standard')",
            params![name, username, email],
        )
        .unwrap();
        db.last_insert_rowid()
    }

    #[test]
    fn standard_emojis_include_letters_and_numbers() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE emojis (id INTEGER PRIMARY KEY, name TEXT UNIQUE, unicode TEXT, filename TEXT);",
        )
        .unwrap();
        seed_standard_emojis(&db).unwrap();
        seed_standard_emojis(&db).unwrap();
        let unicode = |name: &str| -> String {
            db.query_row("SELECT unicode FROM emojis WHERE name = ?1", [name], |row| row.get(0))
                .unwrap()
        };
        assert_eq!(unicode("regional_indicator_a"), "\u{1F1E6}");
        assert_eq!(unicode("regional_indicator_z"), "\u{1F1FF}");
        assert_eq!(unicode("one"), "1\u{FE0F}\u{20E3}");
        let letters: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM emojis WHERE name LIKE 'regional_indicator_%'",
                [],
                |row| row.get(0),
            )
            .unwrap();
        assert_eq!(letters, 26);
    }

    #[test]
    fn discarding_failed_message_restores_thread_and_read_positions() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "PRAGMA foreign_keys = ON;
             CREATE TABLE messages (id INTEGER PRIMARY KEY, thread_id INTEGER, deleted_at TEXT);
             CREATE TABLE threads (id INTEGER PRIMARY KEY, last_message_id INTEGER REFERENCES messages(id));
             CREATE TABLE last_seen (thread_id INTEGER, message_id INTEGER REFERENCES messages(id) ON DELETE CASCADE);
             INSERT INTO messages VALUES (1, 1, NULL), (2, 1, NULL);
             INSERT INTO threads VALUES (1, 2);
             INSERT INTO last_seen VALUES (1, 2);",
        )
        .unwrap();

        delete_message(&db, 2).unwrap();
        assert_eq!(
            db.query_row("SELECT last_message_id FROM threads", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        assert_eq!(
            db.query_row("SELECT message_id FROM last_seen", [], |row| row
                .get::<_, i64>(0))
                .unwrap(),
            1
        );
        delete_message(&db, 1).unwrap();
        assert_eq!(
            db.query_row("SELECT last_message_id FROM threads", [], |row| row
                .get::<_, Option<i64>>(0))
                .unwrap(),
            None
        );
        assert_eq!(
            db.query_row("SELECT message_id FROM last_seen", [], |row| row
                .get::<_, Option<i64>>(0))
                .unwrap(),
            None
        );
    }

    #[test]
    fn reaction_reactors_keep_user_ids_and_removal_is_scoped_and_idempotent() {
        let db = Connection::open_in_memory().unwrap();
        db.execute_batch(
            "CREATE TABLE users (id INTEGER, name TEXT, picture TEXT);
             CREATE TABLE messages (id INTEGER, thread_id INTEGER, user_id INTEGER,
                 created_at TEXT, content TEXT, attachments TEXT, deleted_at TEXT);
             CREATE TABLE emojis (id INTEGER, name TEXT, unicode TEXT, filename TEXT);
             CREATE TABLE reactions (message_id INTEGER, user_id INTEGER, emoji_id INTEGER);
             INSERT INTO users VALUES (1, 'Same name', NULL), (2, 'Same name', NULL);
             INSERT INTO messages VALUES (1, 1, 1, '2024-01-01', 'hello', '[]', NULL);
             INSERT INTO emojis VALUES (1, 'bird', '🐦', NULL);
             INSERT INTO reactions VALUES (1, 1, 1), (1, 2, 1);",
        )
        .unwrap();
        let messages = [
            load_message(&db, 1, 1).unwrap().unwrap(),
            load_messages(&db, 1, 1, None, 10).unwrap().remove(0),
            load_messages_before(&db, 1, 1, 2, 10).unwrap().remove(0),
            load_messages_after(&db, 1, 1, 0, 10).unwrap().remove(0),
        ];
        for message in messages {
            let mut ids: Vec<_> = message.reactions[0].reactors.iter().map(|r| r.id).collect();
            ids.sort_unstable();
            assert_eq!(ids, [1, 2]);
        }

        remove_reaction(&db, 1, 1, 1).unwrap();
        remove_reaction(&db, 1, 1, 1).unwrap();
        let remaining = load_message(&db, 2, 1).unwrap().unwrap();
        assert_eq!(remaining.reactions[0].count, 1);
        assert_eq!(remaining.reactions[0].reactors[0].id, 2);
    }

    #[test]
    fn mentions_preserve_unread_position_and_mark_thread_tagged() {
        let path = std::env::temp_dir().join(format!(
            "cheep-mention-state-{}.sqlite3",
            rand::random::<u128>()
        ));
        let admin = BootstrapAdmin {
            name: "Admin".into(),
            email: "admin@example.test".into(),
            password: "password".into(),
        };
        let db = open_database(&path, Some(&admin)).unwrap();
        let user = find_user_by_email(&db, &admin.email).unwrap().unwrap();
        let other = create_test_user(&db, "Other", "other", "other@example.test");
        let thread = create_thread(&db, "Mentions", None).unwrap();
        let first = insert_message(&db, thread, other, "first").unwrap();
        mark_seen(&db, user.id, thread, first).unwrap();
        insert_message(&db, thread, other, "hello @admin").unwrap();
        insert_message(&db, thread, other, "again @admin").unwrap();
        let state = load_threads(&db, user.id)
            .unwrap()
            .into_iter()
            .find(|item| item.id == thread)
            .unwrap();
        assert!(state.tagged);
        assert!(state.unread);
        assert_eq!(state.unread_count, 2);
        let activity = load_thread_activity(&db, user.id, thread).unwrap().unwrap();
        assert!(activity.tagged);
        assert_eq!(activity.unread_count, 2);
        assert_eq!(last_seen_message_id(&db, user.id, thread).unwrap(), first);
        let new_thread = create_thread(&db, "First mention", None).unwrap();
        insert_message(&db, new_thread, other, "@admin").unwrap();
        let state = load_threads(&db, user.id)
            .unwrap()
            .into_iter()
            .find(|item| item.id == new_thread)
            .unwrap();
        assert!(state.tagged);
        assert_eq!(state.unread_count, 1);
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn existing_last_seen_rows_survive_nullable_migration() {
        let path = std::env::temp_dir().join(format!(
            "cheep-mention-migration-{}.sqlite3",
            rand::random::<u128>()
        ));
        let admin = BootstrapAdmin {
            name: "Admin".into(),
            email: "admin@example.test".into(),
            password: "password".into(),
        };
        let db = open_database(&path, Some(&admin)).unwrap();
        let user = find_user_by_email(&db, &admin.email).unwrap().unwrap();
        let message = insert_message(&db, 1, user.id, "existing").unwrap();
        mark_seen(&db, user.id, 1, message).unwrap();
        db.execute_batch(
            "CREATE TABLE last_seen_old (
                user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
                thread_id INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
                message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
                tagged INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (user_id, thread_id)
            );
            INSERT INTO last_seen_old SELECT * FROM last_seen;
            DROP TABLE last_seen;
            ALTER TABLE last_seen_old RENAME TO last_seen;",
        )
        .unwrap();
        drop(db);
        let db = open_database(&path, None).unwrap();
        assert_eq!(last_seen_message_id(&db, user.id, 1).unwrap(), message);
        let thread = create_thread(&db, "New", None).unwrap();
        let mention = insert_message(&db, thread, user.id, "@admin").unwrap();
        assert_eq!(last_seen_message_id(&db, user.id, thread).unwrap(), 0);
        mark_seen(&db, user.id, thread, mention).unwrap();
        assert_eq!(last_seen_message_id(&db, user.id, thread).unwrap(), mention);
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn archiving_a_thread_archives_descendants_and_unread_counts_messages() {
        let path = std::env::temp_dir().join(format!(
            "cheep-thread-state-{}.sqlite3",
            rand::random::<u128>()
        ));
        let admin = BootstrapAdmin {
            name: "Admin".into(),
            email: "admin@example.test".into(),
            password: "password".into(),
        };
        let db = open_database(&path, Some(&admin)).unwrap();
        let user = find_user_by_email(&db, &admin.email).unwrap().unwrap();
        let other_id = create_test_user(&db, "Other", "other", "other@example.test");
        let child = create_thread(&db, "Child", Some(1)).unwrap();
        let grandchild = create_thread(&db, "Grandchild", Some(child)).unwrap();
        let first = insert_message(&db, child, other_id, "one").unwrap();
        insert_message(&db, child, user.id, "own post").unwrap();
        insert_message(&db, child, other_id, "two").unwrap();
        mark_seen(&db, user.id, child, first).unwrap();

        let threads = load_threads(&db, user.id).unwrap();
        let child_state = threads.iter().find(|thread| thread.id == child).unwrap();
        assert!(child_state.unread);
        assert_eq!(child_state.unread_count, 1);
        let own_thread = create_thread(&db, "Own posts", None).unwrap();
        insert_message(&db, own_thread, user.id, "mine").unwrap();
        let own_state = load_threads(&db, user.id)
            .unwrap()
            .into_iter()
            .find(|thread| thread.id == own_thread)
            .unwrap();
        assert!(!own_state.unread);
        assert_eq!(own_state.unread_count, 0);

        assert!(toggle_archive(&db, 1).unwrap());
        let threads = load_threads(&db, user.id).unwrap();
        assert!(
            threads
                .iter()
                .find(|thread| thread.id == grandchild)
                .unwrap()
                .archived
        );
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn mention_recipients_exclude_author_and_muted_users() {
        let path = std::env::temp_dir().join(format!(
            "cheep-push-recipients-{}.sqlite3",
            rand::random::<u128>()
        ));
        let admin = BootstrapAdmin {
            name: "Admin".into(),
            email: "admin@example.test".into(),
            password: "password".into(),
        };
        let db = open_database(&path, Some(&admin)).unwrap();
        let author = find_user_by_email(&db, &admin.email).unwrap().unwrap();
        let recipient = create_test_user(&db, "Wren", "wren", "wren@example.test");
        let thread = create_thread(&db, "Push", None).unwrap();
        let mentioned =
            mentioned_user_ids(&db, "hello @wren and @admin", thread, author.id).unwrap();
        assert_eq!(mentioned, [recipient]);
        toggle_mute(&db, recipient, thread).unwrap();
        assert!(
            mentioned_user_ids(&db, "@wren", thread, author.id)
                .unwrap()
                .is_empty()
        );
        save_push_subscription(&db, recipient, "https://push.example/one", "{}").unwrap();
        assert_eq!(load_push_subscriptions(&db, &[recipient]).unwrap(), ["{}"]);
        delete_push_subscription(&db, recipient, "https://push.example/one").unwrap();
        assert!(
            load_push_subscriptions(&db, &[recipient])
                .unwrap()
                .is_empty()
        );
        drop(db);
        std::fs::remove_file(path).unwrap();
    }

    #[test]
    fn message_windows_paginate_in_both_directions() {
        let path = std::env::temp_dir().join(format!(
            "cheep-message-window-{}.sqlite3",
            rand::random::<u128>()
        ));
        let admin = BootstrapAdmin {
            name: "Admin".into(),
            email: "admin@example.test".into(),
            password: "password".into(),
        };
        let db = open_database(&path, Some(&admin)).unwrap();
        let user = find_user_by_email(&db, &admin.email).unwrap().unwrap();
        let thread_id = create_thread(&db, "Long", None).unwrap();
        let mut ids = Vec::new();
        for index in 0..120 {
            ids.push(insert_message(&db, thread_id, user.id, &format!("message {index}")).unwrap());
        }
        let target = load_messages(&db, user.id, thread_id, Some(ids[60]), 50).unwrap();
        assert_eq!(target.len(), 50);
        assert!(target.iter().any(|message| message.id == ids[60]));
        let older = load_messages_before(&db, user.id, thread_id, target[0].id, 50).unwrap();
        let newer = load_messages_after(&db, user.id, thread_id, target[49].id, 50).unwrap();
        assert_eq!(older.len() as i64, target[0].id - ids[0]);
        assert!(newer.len() <= 50);
        assert!(older.iter().all(|message| message.id < target[0].id));
        assert!(newer.iter().all(|message| message.id > target[49].id));
        drop(db);
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn soft_deleted_messages_and_users_can_be_restored() {
        let path = std::env::temp_dir().join(format!(
            "cheep-soft-delete-{}.sqlite3",
            rand::random::<u128>()
        ));
        let admin = BootstrapAdmin {
            name: "Admin".into(),
            email: "admin@example.test".into(),
            password: "password".into(),
        };
        let db = open_database(&path, Some(&admin)).unwrap();
        let owner = find_user_by_email(&db, &admin.email).unwrap().unwrap();
        let user_id = create_test_user(&db, "Deleted", "deleted", "deleted@example.test");
        let message_id = insert_message(&db, 1, owner.id, "temporary").unwrap();
        assert!(delete_message_for_user(&db, message_id, owner.id, false).unwrap());
        assert!(load_message(&db, owner.id, message_id).unwrap().is_none());
        assert!(restore_message(&db, message_id).unwrap());
        assert!(load_message(&db, owner.id, message_id).unwrap().is_some());
        assert!(kick_user(&db, owner.id, user_id).unwrap());
        assert!(
            load_users(&db)
                .unwrap()
                .iter()
                .all(|user| user.id != user_id)
        );
        assert!(restore_user(&db, user_id).unwrap());
        assert!(
            load_users(&db)
                .unwrap()
                .iter()
                .any(|user| user.id == user_id)
        );
        drop(db);
        let _ = std::fs::remove_file(path);
    }
}
