# Architecture

## Goals

- Minimal code and dependencies
- Low resource usage
- One self-contained binary for x64 and aarch64
- Offline operation with no external frontend assets
- SQLite settings that reduce writes and SD-card wear

The server embeds HTMX, the HTMX SSE extension, CSS, and license text.

## Database

SQLite database path: `CHEEP_DB_PATH`, defaulting to `cheep.db`.

```sql
CREATE TABLE messages (
    id INTEGER PRIMARY KEY,
    content TEXT NOT NULL,
    created_at TEXT NOT NULL DEFAULT CURRENT_TIMESTAMP
);
```

SQLite uses WAL, `synchronous=NORMAL`, a 5-second busy timeout, a 1000-page
autocheckpoint, a 64 MiB WAL limit, a 4 MiB cache, and no mmap.

## HTTP endpoints

| Method | Path | Purpose |
| --- | --- | --- |
| `GET` | `/` | Render the chat page and stored messages |
| `POST` | `/messages` | Store a 1-4096 byte message and publish it |
| `GET` | `/events` | SSE stream for live message fragments |
| `GET` | `/htmx.js` | Embedded HTMX client |
| `GET` | `/sse.js` | Embedded HTMX SSE extension |
| `GET` | `/licenses.txt` | Embedded third-party license text |
| `GET` | `/favicon.ico` | Redirect to the license text |

Messages are stored in SQLite. `/` loads persisted history; `/events` sends
subsequent updates through an in-memory broadcast channel.
