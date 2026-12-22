# cheep 🐤

Cheep is a minimalist group chat server built on Rust, SQLite and HTMX.

It was designed as a fun project to see how small and efficient I could
squeeze a discord clone. I run a server for my friends on a raspberry pi 4.

## System Requirements

| Active users | RAM* | CPU | Disk** |
| ---: | | ---: | --- | ---: |
| 5 | 60 MB | 1 core | 30 MB + uploads |
| 50 | 60–70 MB | 1–2 cores | 300 MB + uploads |
| 1,000 | 130 MB | 4+ cores | 5 GB + uploads |
| 10,000 | 750–900 MB | 6+ cores | 50 GB + uploads |

*RSS estimate for this process; if sizing a server or VM double this value to ensure you have enough space for the base OS and filesystem cache. Usage scales with active sessions - estimates are worst case if all users are online concurrently.

**Storage estimates for 1 year assuming average per-user posting rates reported by [slack](https://www.salesforce.com/news/stories/slack-stats/).

see benchmarking.md for methodology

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

Requires Rust with Cargo.

```sh
cargo build --release
```

The UI stylesheet is precompiled with Tailwind CSS.
Tailwind is not required at build time for rust changes; it is only required if you want to edit the stylesheet (`src/templates/tailwind.css`).

To rebuild the stylesheet after editing, install and run tailwind with:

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

The AI received a lot of active and opinionated guidance. 
All code has been human-reviewed. Many functional first drafts 
were scrapped and reworked until I was satisfied they were readable, 
well organized and as simple as possible. The database schema,
HTTP endpoints, security model and concurrency got very close scrutiny.
HTML layout, CSS and the small amount of client-side javascript were
more vibes-based.

If you go in with ten dollars and no supervision your results
may vary.

## Should I use this?

I make no guarantees about anything, but it's good enough for me.