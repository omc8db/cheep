# Architecture

## Goals

- Minimal code and dependencies
- Low resource usage
- One self-contained binary for x64 and aarch64
- Offline operation with no external frontend assets
- SQLite settings that reduce writes and SD-card wear

The server embeds HTMX, the HTMX SSE extension, CSS, and license text.
HTML templates and frontend scripts live in `src/templates` and are embedded at build time.
Versioned JavaScript and CSS assets are cached immutably. Authenticated uploads
are privately cached for one year as immutable files. The authenticated emoji
catalog is fetched on demand and privately cached with ETag revalidation, so
custom emoji changes are reflected on the next page load.

## Configuration

| Variable | Default | Purpose |
| --- | --- | --- |
| `CHEEP_DB_PATH` | `cheep.sqlite3` | SQLite database path |
| `CHEEP_BIND` | `0.0.0.0:3000` | HTTP listener address |
| `CHEEP_UPLOADS_DIR` | `uploads` | Uploaded messages, profile pictures, and custom emoji directory |
| `CHEEP_SECURE_COOKIES` | disabled | Set to `true` to add `Secure` to session cookies |
| `CHEEP_SERVER_NAME` | `Cheep` | Server name shown on invite signup pages |
| `CHEEP_ADMIN_USERNAME` | none | Initial administrator display name; required only for a new database |
| `CHEEP_ADMIN_EMAIL` | none | Initial administrator email; required only for a new database |
| `CHEEP_ADMIN_PASSWORD` | none | Initial administrator password (8–128 bytes); required only for a new database |
| `CHEEP_SEED_TEST_DB` | disabled | Set to `1` to add the bird-themed demo dataset |

## Database

SQLite database path: `CHEEP_DB_PATH`, defaulting to `cheep.sqlite3`.

```sql
users(id, name, username UNIQUE, email UNIQUE, password_hash, picture, role, deleted_at, created_at)
sessions(id PRIMARY KEY, user_id, expires_at)
server_settings(key PRIMARY KEY, value)
invites(code PRIMARY KEY, created_by, created_at, expires_at, used_at, used_by)
threads(id, name, parent_id, last_message_id, archived)
messages(id, thread_id, user_id, created_at, content, attachments, deleted_at)
emojis(id, name UNIQUE, unicode, filename)
reactions(message_id, user_id, emoji_id)
last_seen(user_id, thread_id, message_id, tagged)
thread_notification_preferences(user_id, thread_id, preference)
```

User ID 1 is reserved for the system account. `attachments` is a JSON array.
Thread notification preferences store compact integer enum values: `0` normal,
`1` muted, and `2` watching. Normal preferences are represented by the absence
of a row.
Users and messages use soft deletion so destructive actions can be undone.
Message search is evaluated with SQLite date/user/thread filters followed by
the configured Rust regular expression.
SQLite tuning settings are optimized to be performant and MicroSD card friendly on a pi
by minimizing fsync calls, using a WAL and doing as much in RAM as possible.
This was a deliberate tradeoff against possibly losing a few seconds of updates on power loss.
It's a casual chat app, it's fine.

### Concurrency

Database connections are owned by `db::Database` and split by workload:

- Interactive reads share a pool sized to the available CPU count, with a
  minimum of two workers.
- Regex searches use the read pool through a semaphore with `pool_size - 1`
  permits. Slow scans can use nearly all available readers, but one connection
  is always left available to normal interactive reads.
- All writes use one dedicated connection. SQLite permits one writer at a
  time, so serializing writes in the application avoids lock retries and makes
  transaction batching predictable.

New messages enter an asynchronous 32-item queue and flush at capacity or
after 25 ms. Each batch is inserted in one transaction, amortizing transaction
and fsync overhead. Live message events use the same capacity/25 ms policy and
are grouped by thread and event type before broadcast, reducing duplicate SSE
fanout work for bursts.

Pool connections use WAL mode, a 5-second busy timeout, `synchronous=NORMAL`,
foreign keys, a 4 MiB page cache, memory temporary storage, and no mmap.
These settings favor concurrent reads and bounded RAM use on small
Raspberry Pi-class hosts while accepting a small crash-recovery window for
non-critical chat updates.

Thread updates are lightweight activity events. A client updates unread state
locally and only reloads the full thread list for structural changes such as
thread creation, rename, or archive state changes. This keeps per-post work from
scaling with the number of connected SSE clients.

## Uploads

Uploads are stored under `CHEEP_UPLOADS_DIR/{message_id}/`.

Profile thumbnails use `profiles/{user_id}-{random_id}.jpg`.

Custom emoji use transparent PNG or original GIF files under `reactions/`.

All uploads are given unique names so they can be marked immutable, which lets
the browser cache them. This prevents re-sending profile pictures, custom reacts
or image uploads on every page load.

## HTTP endpoints

| Method | Path | Purpose |
| --- | --- | --- |
| `GET` | `/` | Landing page, or redirect to General |
| `GET/POST` | `/login` | Account access |
| `GET` | `/invite/new` | Start creating an invite |
| `POST` | `/invites` | Create a one-week, one-time invite |
| `GET` | `/invites/{code}/qr?base={origin}` | Render an invite QR code using the client-provided origin |
| `GET/POST` | `/invite/{code}` | View and consume an invite |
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
| `POST` | `/threads/{id}/notifications` | Set thread notification preference |
| `POST` | `/threads/{id}/archive` | Toggle thread archive |
| `POST` | `/threads/read` | Mark every thread read |
| `GET` | `/events?thread_id={id}` | Authenticated SSE stream |
| `GET` | `/messages/{id}/edit` | Edit-own-message form |
| `POST` | `/messages/{id}` | Save own message edit |
| `POST` | `/messages/{id}/delete` | Delete own/admin message |
| `POST` | `/messages/{id}/react` | Add a reaction |
| `GET/POST` | `/reactions` | Custom emoji page/upload |
| `GET` | `/emoji-catalog` | Authenticated, revalidated reaction catalog |
| `GET` | `/search` | Regex body search with date range |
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
The page closes that connection on `beforeunload`.

## Security

Passwords are hashed with Argon2 and a random salt for every account. Sessions
and account data are stored in SQLite. Session cookies are `HttpOnly` and
`SameSite=Lax`, and `CHEEP_SECURE_COOKIES=true` adds the `Secure` attribute.
Login failures are limited to five attempts per email per five minutes in
memory. Password verification uses the same hashing path when an email is
absent to reduce account-discovery timing differences.

New accounts can only be created with an invite from an existing member.
Invite codes are randomly generated, expire after one week, and can be consumed
only once.

A new database requires explicit bootstrap administrator credentials. The
bootstrap environment variables are not needed after initialization.
Administrators can change other users' roles, delete messages and remove accounts.
