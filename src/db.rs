use std::{error::Error, path::Path};

use argon2::{Argon2, PasswordHasher};
use rusqlite::{Connection, OptionalExtension, params};

#[derive(Clone)]
pub struct User {
    pub id: i64,
    pub name: String,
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

pub fn open_database(
    path: &Path,
    admin: Option<&BootstrapAdmin>,
) -> Result<Connection, Box<dyn Error>> {
    if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
        std::fs::create_dir_all(parent)?;
    }

    let db = Connection::open(path)?;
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
            || admin.email.trim().eq_ignore_ascii_case("legacy@localhost")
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
            email TEXT NOT NULL UNIQUE,
            password_hash TEXT NOT NULL,
            picture TEXT,
            role TEXT NOT NULL DEFAULT 'standard',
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
            parent_id INTEGER REFERENCES threads(id) ON DELETE SET NULL,
            archived INTEGER NOT NULL DEFAULT 0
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

        CREATE TABLE IF NOT EXISTS last_seen (
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            thread_id INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
            message_id INTEGER NOT NULL REFERENCES messages(id) ON DELETE CASCADE,
            tagged INTEGER NOT NULL DEFAULT 0,
            PRIMARY KEY (user_id, thread_id)
        );

        CREATE TABLE IF NOT EXISTS mutes (
            user_id INTEGER NOT NULL REFERENCES users(id) ON DELETE CASCADE,
            thread_id INTEGER NOT NULL REFERENCES threads(id) ON DELETE CASCADE,
            PRIMARY KEY (user_id, thread_id)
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

    migrate_legacy_messages(&db)?;
    migrate_legacy_users(&db)?;
    migrate_legacy_last_seen(&db)?;
    migrate_legacy_threads(&db)?;
    migrate_system_messages(&db)?;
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
        WHERE user_id IS NULL AND is_system = 0;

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

    seed_standard_emojis(&db)?;

    if is_new {
        let admin = admin.expect("bootstrap admin validated");
        let hash = Argon2::default()
            .hash_password(admin.password.as_bytes())
            .map_err(|_| "could not hash bootstrap password")?
            .to_string();
        db.execute(
            "INSERT INTO users (name, email, password_hash, role) VALUES (?1, ?2, ?3, 'admin')",
            params![admin.name.trim(), admin.email.trim().to_lowercase(), hash],
        )?;
    }
    db.execute_batch("COMMIT")?;
    Ok(db)
}

fn migrate_system_messages(db: &Connection) -> rusqlite::Result<()> {
    let columns = db
        .prepare("PRAGMA table_info(messages)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !columns.iter().any(|name| name == "is_system") {
        db.execute(
            "ALTER TABLE messages ADD COLUMN is_system INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    Ok(())
}

fn migrate_legacy_users(db: &Connection) -> rusqlite::Result<()> {
    let columns = db
        .prepare("PRAGMA table_info(users)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !columns.iter().any(|name| name == "role") {
        db.execute(
            "ALTER TABLE users ADD COLUMN role TEXT NOT NULL DEFAULT 'standard'",
            [],
        )?;
    }

    Ok(())
}

fn migrate_legacy_last_seen(db: &Connection) -> rusqlite::Result<()> {
    let columns = db
        .prepare("PRAGMA table_info(last_seen)")?
        .query_map([], |row| row.get::<_, String>(1))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    if !columns.iter().any(|name| name == "tagged") {
        db.execute(
            "ALTER TABLE last_seen ADD COLUMN tagged INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    Ok(())
}

fn seed_standard_emojis(db: &Connection) -> rusqlite::Result<()> {
    let mut statement =
        db.prepare("INSERT OR IGNORE INTO emojis (name, unicode) VALUES (?1, ?2)")?;
    for emoji in emojis::iter() {
        if let Some(name) = emoji.shortcode() {
            statement.execute(params![name, emoji.as_str()])?;
        }
    }
    Ok(())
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
    if !columns.iter().any(|name| name == "archived") {
        db.execute(
            "ALTER TABLE threads ADD COLUMN archived INTEGER NOT NULL DEFAULT 0",
            [],
        )?;
    }
    Ok(())
}

pub fn find_user_by_email(db: &Connection, email: &str) -> rusqlite::Result<Option<User>> {
    db.query_row(
        "SELECT id, name, password_hash, picture, role, email
         FROM users WHERE email = ?1",
        [email],
        |row| {
            Ok(User {
                id: row.get(0)?,
                name: row.get(1)?,
                password_hash: row.get(2)?,
                picture: row.get(3)?,
                role: row.get(4)?,
                email: row.get(5)?,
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
) -> rusqlite::Result<(i64, i64)> {
    let tx = db.unchecked_transaction()?;
    db.execute(
        "INSERT INTO users (name, email, password_hash, role)
         VALUES (?1, ?2, ?3, 'unverified')",
        params![name, email, password_hash],
    )?;
    let id = db.last_insert_rowid();
    let message_id = insert_system_message(
        db,
        &format!("User {name} ({email}) requested to join the server. An admin must approve."),
    )?;
    tx.commit()?;
    Ok((id, message_id))
}

fn insert_system_message(db: &Connection, content: &str) -> rusqlite::Result<i64> {
    db.execute(
        "INSERT INTO messages (thread_id, content, is_system) VALUES (1, ?1, 1)",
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
        "SELECT users.id, users.name, users.password_hash, users.picture, users.role, users.email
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
                role: row.get(4)?,
                email: row.get(5)?,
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

pub fn load_threads(db: &Connection, user_id: i64) -> rusqlite::Result<Vec<Thread>> {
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
                      AND messages.user_id != ?1
                      AND messages.id > COALESCE((
                        SELECT message_id FROM last_seen
                        WHERE last_seen.user_id = ?1
                          AND last_seen.thread_id = threads.id
                      ), 0)
                ),
                (SELECT COUNT(*) FROM messages
                 WHERE messages.thread_id = threads.id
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
         ORDER BY threads.id",
    )?;
    let rows = statement.query_map([user_id], |row| {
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

pub fn load_messages(
    db: &Connection,
    user_id: i64,
    thread_id: i64,
    before: Option<i64>,
    limit: i64,
) -> rusqlite::Result<Vec<Message>> {
    let mut statement = db.prepare(
        "SELECT messages.id, messages.user_id, CASE WHEN messages.is_system = 1 THEN 'System' ELSE COALESCE(users.name, 'Legacy') END,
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
         WHERE messages.thread_id = ?1
         ORDER BY
           CASE WHEN ?2 IS NULL THEN messages.id END DESC,
           CASE WHEN ?2 IS NOT NULL THEN ABS(messages.id - ?2) END ASC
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
        "SELECT messages.id, messages.user_id, CASE WHEN messages.is_system = 1 THEN 'System' ELSE COALESCE(users.name, 'Legacy') END,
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
         WHERE messages.thread_id = ?1 AND messages.id < ?2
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
         WHERE thread_id = ?1 AND date(created_at) >= date(?2)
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
                CASE WHEN messages.is_system = 1 THEN 'System' ELSE COALESCE(users.name, 'Legacy') END,
                users.picture, messages.created_at, messages.content, messages.attachments,
                COALESCE((
                    SELECT json_group_array(json_object(
                        'emoji_id', emojis.id, 'name', emojis.name,
                        'unicode', emojis.unicode, 'filename', emojis.filename,
                        'count', reaction_counts.count,
                        'reactors', (
                            SELECT json_group_array(json_object('name', users.name, 'picture', users.picture))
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
         WHERE messages.thread_id = ?1 AND {predicate}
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
        "SELECT messages.id, messages.user_id, CASE WHEN messages.is_system = 1 THEN 'System' ELSE COALESCE(users.name, 'Legacy') END,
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
         WHERE messages.id = ?1",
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
        "SELECT thread_id FROM messages WHERE id = ?1",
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

    let mut statement = db.prepare("SELECT id, name FROM users")?;
    let users = statement
        .query_map([], |row| {
            Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?))
        })?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    let content = content.to_lowercase();
    for (user_id, name) in users {
        if content.contains(&format!("@{}", name.to_lowercase())) {
            db.execute(
                "INSERT INTO last_seen (user_id, thread_id, message_id, tagged)
                 VALUES (?1, ?2, ?3, 1)
                 ON CONFLICT(user_id, thread_id)
                 DO UPDATE SET message_id = MAX(message_id, excluded.message_id),
                               tagged = 1",
                params![user_id, thread_id, id],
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
    db.execute("DELETE FROM messages WHERE id = ?1", [message_id])?;
    Ok(())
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
             WHERE id = ?1 AND (?2 OR user_id = ?3)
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
             WHERE thread_id = threads.id AND id != ?1
         )
         WHERE last_message_id = ?1",
        [message_id],
    )?;
    let deleted = db.execute(
        "DELETE FROM messages
         WHERE id = ?1 AND (?2 OR user_id = ?3)",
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
         DO UPDATE SET message_id = MAX(message_id, excluded.message_id),
                       tagged = 0",
        params![user_id, thread_id, message_id],
    )?;
    Ok(())
}

pub fn mark_all_seen(db: &Connection, user_id: i64) -> rusqlite::Result<()> {
    db.execute(
        "INSERT INTO last_seen (user_id, thread_id, message_id, tagged)
         SELECT ?1, threads.id, COALESCE(threads.last_message_id, 0), 0
         FROM threads
         WHERE threads.last_message_id IS NOT NULL
         ON CONFLICT(user_id, thread_id)
         DO UPDATE SET message_id = MAX(message_id, excluded.message_id),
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
        "SELECT id, name, password_hash, picture, role, email
         FROM users WHERE email != 'legacy@localhost'
         ORDER BY CASE role WHEN 'admin' THEN 0 WHEN 'standard' THEN 1 ELSE 2 END, name COLLATE NOCASE, id",
    )?;
    let rows = statement.query_map([], |row| {
        Ok(User {
            id: row.get(0)?,
            name: row.get(1)?,
            password_hash: row.get(2)?,
            picture: row.get(3)?,
            role: row.get(4)?,
            email: row.get(5)?,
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

    Ok(db.execute("DELETE FROM users WHERE id = ?1", [target_id])? == 1)
}

pub fn set_user_role(
    db: &Connection,
    admin_id: i64,
    target_id: i64,
    role: &str,
) -> rusqlite::Result<Option<Option<i64>>> {
    if role != "standard" && role != "admin" {
        return Ok(None);
    }
    let admin = db.query_row(
        "SELECT role = 'admin' FROM users WHERE id = ?1",
        [admin_id],
        |row| row.get::<_, bool>(0),
    )?;
    if !admin || admin_id == target_id {
        return Ok(None);
    }
    let tx = db.unchecked_transaction()?;
    let target: Option<(String, String)> = db
        .query_row(
            "SELECT name, role FROM users WHERE id = ?1",
            [target_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((target_name, old_role)) = target else {
        return Ok(None);
    };
    if old_role == "unverified" && role != "standard" {
        return Ok(None);
    }
    db.execute(
        "UPDATE users SET role = ?1 WHERE id = ?2",
        params![role, target_id],
    )?;
    let message_id = if old_role == "unverified" {
        let admin_name: String =
            db.query_row("SELECT name FROM users WHERE id = ?1", [admin_id], |row| {
                row.get(0)
            })?;
        Some(insert_system_message(
            db,
            &format!("Admin {admin_name} approved {target_name}. Welcome!"),
        )?)
    } else {
        None
    };
    tx.commit()?;
    Ok(Some(message_id))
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
        db.execute(
            "INSERT OR IGNORE INTO users (name, email, password_hash, role)
             VALUES (?1, ?2, ?3, ?4)",
            params![name, email, password_hash, role],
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
             WHERE email != 'legacy@localhost'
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
                SELECT MAX(id) FROM messages WHERE thread_id = threads.id
            );",
        )?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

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
        let (other_id, _) = create_user(&db, "Other", "other@example.test", "hash").unwrap();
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
}
