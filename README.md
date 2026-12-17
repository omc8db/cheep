# cheep

A minimal chat prototype using Rust, Axum, SQLite, HTMX, and server-sent events.

## Build

Requires Rust with Cargo.

```sh
cargo build --release
```

The release binary is `target/release/cheep`. It embeds the frontend assets and
does not require an internet connection at runtime.

## Run

```sh
CHEEP_DB_PATH=cheep.db CHEEP_BIND=0.0.0.0:3000 ./target/release/cheep
```

- `CHEEP_DB_PATH` defaults to `cheep.db`.
- `CHEEP_BIND` defaults to `0.0.0.0:3000`.

Open `http://localhost:3000`.

## Test

```sh
cargo test
```
