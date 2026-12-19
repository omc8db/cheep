# Architecture

## Goals

- Minimal code and dependencies
- Low resource usage
- One self-contained binary for x64 and aarch64
- Offline operation with no external frontend assets
- SQLite settings that reduce writes and SD-card wear

The server embeds HTMX, the HTMX SSE extension, CSS, and license text.
HTML templates and frontend scripts live in `src/templates` and are embedded at build time.
Versioned JavaScript and CSS assets are cached immutably. The authenticated emoji
catalog is fetched on demand and privately cached with ETag revalidation, so
custom emoji changes are reflected on the next page load.
Passwords use randomly salted Argon2. Sessions and account data use SQLite.
Login failures are limited to five per email per five minutes in memory; new
accounts await admin approval, announced by System messages in General.

## Database

SQLite database path: `CHEEP_DB_PATH`, defaulting to `cheep.sqlite3`.

```sql
users(id, name, username UNIQUE, email UNIQUE, password_hash, picture, role, deleted_at, created_at)
sessions(id PRIMARY KEY, user_id, expires_at)
threads(id, name, parent_id, last_message_id, archived)
messages(id, thread_id, user_id, created_at, content, attachments, deleted_at)
emojis(id, name UNIQUE, unicode, filename)
reactions(message_id, user_id, emoji_id)
last_seen(user_id, thread_id, message_id, tagged)
mutes(user_id, thread_id)
```

User ID 1 is reserved for the system account. `attachments` is a JSON array.
Users and messages use soft deletion so destructive actions can be undone.
Message search is evaluated with SQLite date/user/thread filters followed by
the configured Rust regular expression, without maintaining an FTS table.
SQLite tuning settings are optimized to be performant and MicroSD card friendly on a pi
by minimizing fsync calls, using a WAL and doing as much in RAM as possible.
This was a deliberate tradeoff against possibly losing a few seconds of updates on power loss.
It's a casual chat app, it's fine.

Uploads are stored under `CHEEP_UPLOADS_DIR/{message_id}/`
Profile thumbnails use `profiles/{user_id}.jpg`
custom emoji use transparent PNG files under `reactions/`.

## HTTP endpoints

| Method | Path | Purpose |
| --- | --- | --- |
| `GET` | `/` | Landing page, or redirect to General |
| `GET/POST` | `/login`, `/register` | Account access |
| `POST` | `/logout` | End the current session |
| `GET` | `/settings` | Profile and password settings |
| `POST` | `/settings/profile`, `/settings/password` | Update account |
| `GET` | `/users` | User list |
| `POST` | `/users/{id}/kick` | Admin-only account removal |
| `POST` | `/users/{id}/role` | Admin-only role change |
| `POST` | `/threads` | Create a top-level or child thread |
| `GET` | `/threads/{id}` | Render a thread and recent messages |
| `GET` | `/threads/{id}/messages` | Load older message fragments |
| `POST` | `/threads/{id}/messages` | Store a message and uploads |
| `POST` | `/threads/{id}/mute` | Toggle thread mute |
| `POST` | `/threads/{id}/archive` | Toggle thread archive |
| `POST` | `/threads/read` | Mark every thread read |
| `GET` | `/events?thread_id={id}` | Authenticated SSE stream |
| `GET` | `/messages/{id}/edit` | Edit-own-message form |
| `POST` | `/messages/{id}` | Save own message edit |
| `POST` | `/messages/{id}/delete` | Delete own/admin message |
| `POST` | `/messages/{id}/react` | Add a reaction |
| `GET/POST` | `/reactions` | Custom emoji page/upload |
| `GET` | `/emoji-catalog` | Authenticated, revalidated reaction catalog |
| `GET` | `/search` | Regex or FTS5 body search with date range |
| `GET` | `/search/results` | Live search HTML fragment |
| `GET` | `/uploads/{path}` | Serve uploaded files |
| `GET` | `/htmx.js` | Embedded HTMX client |
| `GET` | `/sse.js` | Embedded HTMX SSE extension |
| `GET` | `/composer.js`, `/shell-events.js`, `/reaction-picker.js` | Embedded UI scripts |
| `GET` | `/style.css` | Embedded application and syntax highlighting CSS |
| `GET` | `/licenses.txt` | Embedded third-party license text |
| `GET` | `/favicon.ico` | Redirect to the license text |

Messages are persisted in SQLite. `/events` multiplexes thread messages,
thread-list updates, and targeted message replacements over one SSE connection.
The page closes that connection on `beforeunload`. Search links open and
highlight the matching message in its normal thread view.
