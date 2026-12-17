# Architecture

## Goals

- Minimal code and dependencies
- Low resource usage
- One self-contained binary for x64 and aarch64
- Offline operation with no external frontend assets
- SQLite settings that reduce writes and SD-card wear

The server embeds HTMX, the HTMX SSE extension, CSS, and license text.
Passwords use Argon2. Sessions and account data use SQLite. OIDC is not
included because a provider-specific authorization/callback flow is not trivial
for this minimal prototype.

## Database

SQLite database path: `CHEEP_DB_PATH`, defaulting to `cheep.db`.

```sql
users(id, name, email UNIQUE, password_hash, picture, created_at)
sessions(id PRIMARY KEY, user_id, expires_at)
threads(id, name, parent_id, last_message_id)
messages(id, thread_id, user_id, created_at, content, attachments)
```

`attachments` is a JSON array. `messages_fts` provides SQLite FTS5 search.
SQLite uses WAL, `synchronous=NORMAL`, a 5-second busy timeout, a 1000-page
autocheckpoint, a 64 MiB WAL limit, a 4 MiB cache, and no mmap.

Uploads are stored under `CHEEP_UPLOADS_DIR/{message_id}/`. Profile thumbnails
are stored under `profiles/{user_id}.jpg`.

## HTTP endpoints

| Method | Path | Purpose |
| --- | --- | --- |
| `GET` | `/` | Landing page, or redirect to General |
| `GET/POST` | `/login`, `/register` | Account access |
| `POST` | `/logout` | End the current session |
| `GET` | `/settings` | Profile and password settings |
| `POST` | `/settings/profile`, `/settings/password` | Update account |
| `POST` | `/threads` | Create a child thread |
| `GET` | `/threads/{id}` | Render a thread and recent messages |
| `GET` | `/threads/{id}/messages` | Load older message fragments |
| `POST` | `/threads/{id}/messages` | Store a message and uploads |
| `GET` | `/events?thread_id={id}` | Authenticated SSE stream |
| `GET` | `/search` | Regex or FTS5 body search with date range |
| `GET` | `/uploads/{path}` | Serve uploaded files |
| `GET` | `/htmx.js` | Embedded HTMX client |
| `GET` | `/sse.js` | Embedded HTMX SSE extension |
| `GET` | `/licenses.txt` | Embedded third-party license text |
| `GET` | `/favicon.ico` | Redirect to the license text |

Messages are persisted in SQLite. `/events` sends subsequent updates through
an in-memory broadcast channel. Search result links open the matching message
in its thread.
