# cheep

A minimal offline chat prototype using Rust, Axum, SQLite, HTMX, and SSE.

It includes account login/registration, profile settings, threaded messages,
Markdown, uploads, pagination, and message search.

## Build

Requires Rust with Cargo.

```sh
cargo build --release
```

The release binary is `target/release/cheep`. Frontend assets are embedded;
runtime operation does not require internet access.

## Run

```sh
CHEEP_DB_PATH=cheep.db CHEEP_BIND=0.0.0.0:3000 ./target/release/cheep
```

- `CHEEP_DB_PATH` defaults to `cheep.db`.
- `CHEEP_BIND` defaults to `0.0.0.0:3000`.
- `CHEEP_UPLOADS_DIR` defaults to `uploads`.
- `CHEEP_MAX_UPLOAD_BYTES` defaults to `26214400` (25 MiB).
- `CHEEP_SECURE_COOKIES=true` adds `Secure` to session cookies.

Open `http://localhost:3000`.

## Test

```sh
cargo test
```
