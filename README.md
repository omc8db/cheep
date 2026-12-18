# cheep

A minimal offline chat prototype using Rust, Axum, SQLite, HTMX, and SSE.

It includes accounts, admin users, threaded Markdown messages, reactions,
uploads, pagination, unread threads, and live search.

## Build

Requires Rust with Cargo.

```sh
cargo build --release
```

The release binary is `target/release/cheep`. Frontend assets are embedded;
runtime operation does not require internet access.

## Run

```sh
CHEEP_DB_PATH=cheep.sqlite3 CHEEP_BIND=0.0.0.0:3000 ./target/release/cheep
```

- `CHEEP_DB_PATH` defaults to `cheep.sqlite3`.
- `CHEEP_BIND` defaults to `0.0.0.0:3000`.
- `CHEEP_UPLOADS_DIR` defaults to `uploads`.
- `CHEEP_MAX_UPLOAD_BYTES` defaults to `26214400` (25 MiB).
- `CHEEP_SECURE_COOKIES=true` adds `Secure` to session cookies.
- `CHEEP_SEED_TEST_DB=1` adds a bird-themed demo dataset.

Open `http://localhost:3000`.

To create a local bird-themed demo database:

```sh
CHEEP_DB_PATH=cheep.sqlite3 CHEEP_SEED_TEST_DB=1 cargo run
```

The seeded admin login is `admin.sparrow@example.test` with password
`test-password`. The seed includes 20 users, 11 child threads, 80 messages per
thread, external profile pictures, image markdown, and reactions. Stop the
server after startup; the database remains at `cheep.sqlite3`.

## Test

```sh
cargo test
```
