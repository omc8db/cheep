# cheep 🐤

Cheep is a minimalist group chat server built on Rust, SQLite and HTMX.

It was designed as a fun project to see how small and efficient I could
squeeze a discord clone. I run a server for my friends on a raspberry pi 4.

## System Requirements

* 64MB RAM
* 15MB free disk space + room for image uploads
* Probably a CPU
* Reachable public IP if you want to put it on the internet

## Feature Roadmap

- [x] User Accounts
- [x] Messaging
- [x] Image and File Uploads
- [x] Admin actions (manage users, remove messages)
- [x] Reacts, including custom emoji
- [x] Nesting Threads
- [x] Unread message indicators and Mentions
- [ ] User tag groups
- [x] Aarch64 cross-compilation
- [ ] Docker images and release binaries
- [ ] Benchmarking
- [x] Push Notifications
- [x] Progressive Web App
- [ ] OIDC Sign-in

## Build

Requires Rust with Cargo. The UI stylesheet is precompiled with Tailwind CSS,
embedded in the Rust binary, and served from `/style.css` as a cacheable asset,
so Tailwind is not needed to run Cheep.

```sh
cargo build --release
```

To rebuild the stylesheet after editing `src/templates/tailwind.css` or the
HTML templates, install the UI development dependencies and run:

```sh
npm install
npm run build:css
```

The HTML templates can be batch-formatted and checked with:

```sh
npm run format:templates
npm run format:templates:check
```

The release binary is `target/release/cheep`. All HTML, JavaScript, CSS, icons,
and SQLite code are embedded. Runtime data consists only of the SQLite database
and the uploads directory.

### Cross-compile for aarch64

The easiest cross-build uses [`cross`](https://github.com/cross-rs/cross), which
provides the compiler and C toolchain inside a container. Docker or Podman must
be installed.

```sh
cargo install cross --locked
rustup target add aarch64-unknown-linux-gnu
cross build --locked --release --target aarch64-unknown-linux-gnu
```

If updating a checkout that previously failed in `build_script_build`, clear
the cross target first:

```sh
cross clean --target aarch64-unknown-linux-gnu
cross build --locked --release --target aarch64-unknown-linux-gnu
```

The glibc binary is:

```text
target/aarch64-unknown-linux-gnu/release/cheep
```

For a static Linux binary with no runtime shared-library dependencies, use the
musl target:

```sh
rustup target add aarch64-unknown-linux-musl
cross build --locked --release --target aarch64-unknown-linux-musl
```

The static binary is:

```text
target/aarch64-unknown-linux-musl/release/cheep
```

Copy the selected binary to the target system and run it from a writable data
directory. Push Notifications require the operating system's native CA certificate
store, so a minimal container still needs a CA certificate bundle installed or
bind-mounted.

## Run

```sh
CHEEP_ADMIN_USERNAME=admin CHEEP_ADMIN_EMAIL=admin@example.com \
CHEEP_ADMIN_PASSWORD='choose-a-password' ./target/release/cheep
```

- A new database requires `CHEEP_ADMIN_USERNAME`, `CHEEP_ADMIN_EMAIL` and
  `CHEEP_ADMIN_PASSWORD` (8–128 bytes); they are not needed on subsequent starts.
- New accounts require a one-time invite link from an existing member. Invites
  expire after one week and appear in the top-right account menu.
- `CHEEP_DB_PATH` defaults to `cheep.sqlite3`.
- `CHEEP_BIND` defaults to `0.0.0.0:3000`.
- `CHEEP_UPLOADS_DIR` defaults to `uploads`.
- `CHEEP_SECURE_COOKIES=true` adds `Secure` to session cookies.
- `CHEEP_SERVER_NAME` defaults to `Cheep` and controls the name shown on invite
  signup pages.
- `CHEEP_SEED_TEST_DB=1` adds a bird-themed demo dataset.

See [ARCHITECTURE.md](ARCHITECTURE.md) for the complete configuration reference.

Open `http://localhost:3000`.

To create a local bird-themed demo database:

```sh
CHEEP_ADMIN_USERNAME=admin CHEEP_ADMIN_EMAIL=admin@example.com \
CHEEP_ADMIN_PASSWORD='choose-a-password' CHEEP_SEED_TEST_DB=1 cargo run
```

The seeded admin login is `admin.sparrow@example.test` with password
`test-password`.

## Test

```sh
cargo test
```

## Is this vibecoded?

Mostly! Extremely cheaply! My budget was ten whole dollars.

If you go in with ten dollars and no supervision your results
may vary.

## Should I use this?

I make no guarantees about anything, but it's good enough for me.