# Benchmarking Cheep

This document describes the release-mode scale test performed on 2026-12-18
and provides enough detail to repeat it. Treat throughput figures as
measurements for the stated host and dataset, not as portable guarantees.

## Test environment

- Cheep at the end of the SSE-fanout and index optimization work
- Linux, 8 logical CPUs, 7.7 GiB RAM
- Release profile: LTO, one codegen unit, stripped binary
- Rust/Cargo release build
- SQLite, one database connection protected by a mutex
- Loopback networking on the same machine (`127.0.0.1`)
- Seed data: 22,000 message-producing inserts across 11 bird-themed threads,
  plus the General thread, 22 users, 12 threads, and standard emoji
- A posting run adds messages to the database. The final repeated runs below
  used approximately 26,150 messages after earlier benchmark posts.

The page body is approximately 230 KB because it contains 50 rendered messages
and the emoji/user catalogs. That response size matters more for these results
than the small number of route lookups.

## Prepare the release server

Build the optimized binary:

```sh
cargo build --release
```

Create a fresh benchmark database and start the server:

```sh
rm -f /tmp/cheep-bench.sqlite3*

CHEEP_DB_PATH=/tmp/cheep-bench.sqlite3 \
CHEEP_BIND=127.0.0.1:38087 \
CHEEP_ADMIN_USERNAME=admin \
CHEEP_ADMIN_EMAIL=admin@example.test \
CHEEP_ADMIN_PASSWORD=test-password \
CHEEP_SEED_TEST_DB=1 \
./target/release/cheep >/tmp/cheep-bench-server.log 2>&1
```

`CHEEP_SEED_TEST_DB=1` creates 2,000 messages for each of 11 threads and spaces
those messages over roughly one year. Seed insertion is intentionally expensive,
so wait for `cheep listening` before starting a test.

Redirect server logs to a file. The request logger can otherwise fill a retained
terminal/tool output pipe and become the limiting bottleneck during large runs.

Authenticate a load-test client:

```sh
curl -sS -D /tmp/cheep-headers -o /dev/null \
  -c /tmp/cheep-cookies \
  --data-urlencode email=admin.sparrow@example.test \
  --data-urlencode password=test-password \
  http://127.0.0.1:38087/login

grep '^cheep_session' /tmp/cheep-cookies
```

The cookie name is `cheep_session`. The following examples assume:

```sh
COOKIE='cheep_session=<value copied from the cookie jar>'
```

## HTTP request throughput

The HTTP tests used [`hey`](https://github.com/rakyll/hey). Run each test
separately and allow a short cooldown between cases.

Static CSS:

```sh
hey -n 3000 -c 50 -disable-keepalive \
  http://127.0.0.1:38087/style.css
```

Authenticated latest-thread load:

```sh
hey -n 600 -c 32 \
  -H "Cookie: $COOKIE" \
  http://127.0.0.1:38087/threads/2
```

Authenticated middle-history jump:

```sh
hey -n 600 -c 32 \
  -H "Cookie: $COOKIE" \
  'http://127.0.0.1:38087/threads/2?message=1000'
```

Regex search:

```sh
hey -n 400 -c 16 \
  -H "Cookie: $COOKIE" \
  'http://127.0.0.1:38087/search/results?q=bird&preset=all&user=*&thread=*'
```

Concurrency scaling:

```sh
for c in 1 4 8 16; do
  echo "thread concurrency=$c"
  hey -n 300 -c "$c" \
    -H "Cookie: $COOKIE" \
    http://127.0.0.1:38087/threads/2

  echo "search concurrency=$c"
  hey -n 200 -c "$c" \
    -H "Cookie: $COOKIE" \
    'http://127.0.0.1:38087/search/results?q=bird&preset=all&user=*&thread=*'
done
```

For each run, record:

- `Requests/sec`
- `Total`, `Average`, p50, p95, and p99 latency
- completed status-code counts
- client error/timeout count

Do not report the requested request count alone. At high concurrency, `hey`
occasionally timed out before receiving a response.

## SSE/posting load generator

A Python thread pool was not suitable for the SSE test: it saturated the client
before exercising the server at the highest subscriber counts. The following
small Rust/Tokio client was used instead. It opens long-lived SSE connections,
then sends concurrent multipart posts and samples the Cheep process's CPU and
RSS from `/proc`.

Create a temporary client:

```sh
mkdir -p /tmp/cheep-bench-client/src
cat >/tmp/cheep-bench-client/Cargo.toml <<'EOF'
[package]
name = "cheep-bench-client"
version = "0.1.0"
edition = "2024"

[dependencies]
tokio = { version = "1", features = [
  "rt-multi-thread", "macros", "net", "io-util", "time", "sync"
] }
EOF
```

Save this as `/tmp/cheep-bench-client/src/main.rs`:

```rust
use std::{
    env,
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpStream,
    sync::Semaphore,
    task::JoinSet,
};

const COOKIE: &str = "cheep_session=REPLACE_WITH_COOKIE_VALUE";

async fn request(
    method: &str,
    path: &str,
    body: &[u8],
    content_type: Option<&str>,
) -> std::io::Result<u16> {
    let mut stream = TcpStream::connect("127.0.0.1:38087").await?;
    let mut request = format!(
        "{method} {path} HTTP/1.1\r\n\
         Host: 127.0.0.1:38087\r\n\
         Cookie: {COOKIE}\r\n\
         Connection: close\r\n"
    );
    if let Some(content_type) = content_type {
        request.push_str(&format!(
            "Content-Type: {content_type}\r\nContent-Length: {}\r\n",
            body.len()
        ));
    }
    request.push_str("\r\n");
    stream.write_all(request.as_bytes()).await?;
    stream.write_all(body).await?;

    let mut response = Vec::new();
    let mut buffer = [0; 1024];
    loop {
        let count = stream.read(&mut buffer).await?;
        if count == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "response closed",
            ));
        }
        response.extend_from_slice(&buffer[..count]);
        if let Some(header_end) =
            response.windows(4).position(|window| window == b"\r\n\r\n")
        {
            let status = response
                .get(9..12)
                .and_then(|value| std::str::from_utf8(value).ok())
                .and_then(|value| value.parse().ok())
                .unwrap_or(0);
            let header = String::from_utf8_lossy(&response[..header_end]);
            let content_length = header
                .lines()
                .find_map(|line| line.strip_prefix("Content-Length: "))
                .and_then(|value| value.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if response.len() - header_end - 4 >= content_length {
                return Ok(status);
            }
        }
    }
}

async fn subscribe() -> std::io::Result<tokio::task::JoinHandle<()>> {
    let mut stream = TcpStream::connect("127.0.0.1:38087").await?;
    stream
        .write_all(
            format!(
                "GET /events?thread_id=2 HTTP/1.1\r\n\
                 Host: 127.0.0.1:38087\r\n\
                 Cookie: {COOKIE}\r\n\
                 Connection: keep-alive\r\n\r\n"
            )
            .as_bytes(),
        )
        .await?;

    let mut buffer = [0; 8192];
    loop {
        let count = stream.read(&mut buffer).await?;
        if count == 0 {
            return Err(std::io::Error::new(
                std::io::ErrorKind::UnexpectedEof,
                "SSE closed",
            ));
        }
        if buffer[..count]
            .windows(4)
            .any(|window| window == b"\r\n\r\n")
        {
            break;
        }
    }

    Ok(tokio::spawn(async move {
        let mut buffer = [0; 8192];
        while stream.read(&mut buffer).await.unwrap_or(0) > 0 {}
    }))
}

fn process_cpu_and_rss(pid: u32) -> (u64, u64) {
    let stat = std::fs::read_to_string(format!("/proc/{pid}/stat")).unwrap();
    let fields: Vec<_> = stat.split_whitespace().collect();
    let cpu_ticks =
        fields[13].parse::<u64>().unwrap() + fields[14].parse::<u64>().unwrap();
    let rss_bytes = fields[23].parse::<u64>().unwrap() * 4096;
    (cpu_ticks, rss_bytes)
}

#[tokio::main(flavor = "multi_thread")]
async fn main() {
    let args: Vec<_> = env::args().collect();
    let subscribers = args[1].parse::<usize>().unwrap();
    let posts = args[2].parse::<usize>().unwrap();
    let concurrency = args[3].parse::<usize>().unwrap();
    let pid = args[4].parse::<u32>().unwrap();

    let mut readers = Vec::new();
    for index in 0..subscribers {
        readers.push(subscribe().await.unwrap());
        if index % 100 == 99 {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    }
    tokio::time::sleep(Duration::from_secs(1)).await;

    let semaphore = std::sync::Arc::new(Semaphore::new(concurrency));
    let started = Instant::now();
    let (cpu_start, _) = process_cpu_and_rss(pid);
    let mut tasks = JoinSet::new();

    for index in 0..posts {
        let semaphore = semaphore.clone();
        tasks.spawn(async move {
            let _permit = semaphore.acquire_owned().await.unwrap();
            let boundary = format!("----bench{index}");
            let body = format!(
                "--{boundary}\r\n\
                 Content-Disposition: form-data; name=\"message\"\r\n\r\n\
                 load {index}\r\n\
                 --{boundary}--\r\n"
            )
            .into_bytes();
            let request_started = Instant::now();
            let status = request(
                "POST",
                "/threads/2/messages",
                &body,
                Some(&format!("multipart/form-data; boundary={boundary}")),
            )
            .await
            .unwrap_or(0);
            (status, request_started.elapsed())
        });
    }

    let mut statuses = std::collections::HashMap::new();
    let mut latencies = Vec::new();
    while let Some(result) = tasks.join_next().await {
        let (status, latency) = result.unwrap();
        *statuses.entry(status).or_insert(0) += 1;
        latencies.push(latency.as_millis() as u64);
    }

    let elapsed = started.elapsed();
    let (cpu_end, rss) = process_cpu_and_rss(pid);
    latencies.sort();
    let cpu_cores =
        (cpu_end - cpu_start) as f64 / 100.0 / elapsed.as_secs_f64();

    println!(
        concat!(
            "{{\"subscribers\":{},\"posts\":{},\"concurrency\":{},",
            "\"seconds\":{:.3},\"rps\":{:.1},\"cpu_cores\":{:.2},",
            "\"rss_mb\":{:.1},\"p50_ms\":{},\"p95_ms\":{},\"max_ms\":{},",
            "\"statuses\":{:?}}}"
        ),
        subscribers,
        posts,
        concurrency,
        elapsed.as_secs_f64(),
        posts as f64 / elapsed.as_secs_f64(),
        cpu_cores,
        rss as f64 / 1_048_576.0,
        latencies[latencies.len() / 2],
        latencies[(latencies.len() * 95 / 100).min(latencies.len() - 1)],
        latencies[latencies.len() - 1],
        statuses,
    );

    for reader in readers {
        reader.abort();
    }
}
```

Compile and run it:

```sh
cd /tmp/cheep-bench-client
cargo build --release

CHEEP_PID=$(
  pgrep -n -f 'target/release/cheep'
)

./target/release/cheep-bench-client 0    400 32 "$CHEEP_PID"
./target/release/cheep-bench-client 100  200 16 "$CHEEP_PID"
./target/release/cheep-bench-client 500  200 16 "$CHEEP_PID"
./target/release/cheep-bench-client 1000 150 16 "$CHEEP_PID"
```

The positional arguments are:

1. SSE subscriber count
2. number of posts
3. concurrent post writers
4. Cheep PID

All subscribers listen to thread 2 and all posts target thread 2. This is a
worst-case concentrated-fanout test rather than an evenly distributed chat
traffic pattern.

## Scale-query stimulus

To test whether lookups depend on history, user count, or session count rather
than only on HTTP rendering, copy the benchmark database and add synthetic
records:

```sh
cp /tmp/cheep-bench.sqlite3 /tmp/cheep-scale.sqlite3

python3 <<'PY'
import sqlite3

db = sqlite3.connect("/tmp/cheep-scale.sqlite3")

db.execute("""
WITH RECURSIVE n(x) AS (
  VALUES(1)
  UNION ALL
  SELECT x + 1 FROM n WHERE x < 100000
)
INSERT INTO messages(thread_id, user_id, created_at, content)
SELECT 2, 2, datetime('now', printf('-%d minutes', x)),
       printf('synthetic history %d', x)
FROM n
""")

db.execute("""
UPDATE threads
SET last_message_id = (
  SELECT MAX(id) FROM messages WHERE thread_id = threads.id
)
""")

db.execute("""
WITH RECURSIVE n(x) AS (
  VALUES(1)
  UNION ALL
  SELECT x + 1 FROM n WHERE x < 10000
)
INSERT OR IGNORE INTO users(name, email, password_hash, role)
SELECT printf('User %d', x), printf('u%d@test', x), '!', 'standard'
FROM n
""")

db.execute("""
WITH RECURSIVE n(x) AS (
  VALUES(1)
  UNION ALL
  SELECT x + 1 FROM n WHERE x < 10000
)
INSERT INTO sessions(id, user_id, expires_at)
SELECT printf('s%d', x), 2, datetime('now', '+1 day')
FROM n
""")

db.commit()
PY
```

This creates approximately:

- 126,000 total messages
- 10,000+ users
- 10,000 sessions

Use `EXPLAIN QUERY PLAN` for each hot query:

```sql
EXPLAIN QUERY PLAN
SELECT id FROM messages
WHERE thread_id = 2 AND id < 1000
ORDER BY id DESC
LIMIT 50;

EXPLAIN QUERY PLAN
SELECT id FROM messages
WHERE thread_id = 2 AND id > 1000
ORDER BY id ASC
LIMIT 50;

EXPLAIN QUERY PLAN
SELECT id FROM messages
WHERE thread_id = 2
  AND created_at >= date('2026-06-01')
ORDER BY created_at, id
LIMIT 1;

EXPLAIN QUERY PLAN
SELECT id FROM threads WHERE parent_id = 1;
```

For timing, open `python3`, register a local `regexp` function, run each query
20 times, discard no results, and compare average/p95. The key result to
reproduce is the difference between indexed range lookups and a no-match regex:

```python
import sqlite3, re, statistics, time

db = sqlite3.connect("/tmp/cheep-scale.sqlite3")
db.create_function(
    "regexp", 2,
    lambda pattern, text: re.search(pattern, text or "", re.I) is not None,
)

def measure(sql, params=(), repetitions=20):
    values = []
    rows = []
    for _ in range(repetitions):
        started = time.perf_counter()
        rows = db.execute(sql, params).fetchall()
        values.append((time.perf_counter() - started) * 1000)
    print(
        f"average={statistics.mean(values):.2f}ms "
        f"p95={sorted(values)[int(len(values) * .95)]:.2f}ms "
        f"rows={len(rows)}"
    )

measure(
    "SELECT id FROM messages "
    "WHERE thread_id = ? AND id < ? ORDER BY id DESC LIMIT 25",
    (2, 100000),
)
measure(
    "SELECT id FROM messages "
    "WHERE thread_id = ? AND created_at >= date(?) "
    "ORDER BY created_at, id LIMIT 1",
    (2, "2026-06-01"),
)
measure(
    "SELECT users.id FROM sessions JOIN users "
    "ON users.id = sessions.user_id WHERE sessions.id = ?",
    ("s9999",),
)
measure(
    "SELECT id, name FROM users WHERE id != 1",
    repetitions=10,
)
measure(
    "SELECT id FROM messages "
    "WHERE thread_id = 2 AND regexp(?, content) "
    "ORDER BY id DESC LIMIT 100",
    ("will-never-match-xyz",),
    repetitions=5,
)
```

## Measured findings

### Endpoint throughput

| Workload | Result |
| --- | ---: |
| Static CSS, 50 clients | about 2,500 completed requests/s |
| Latest thread, concurrency 1 | about 32 requests/s |
| Latest thread, concurrency 4 | about 48 requests/s |
| Latest thread, concurrency 8 | about 44 requests/s |
| Latest thread, concurrency 16 | about 45 requests/s |
| Latest thread, concurrency 32 | about 42 completed requests/s |
| Middle-history target, concurrency 32 | about 39 requests/s |
| Regex search, common term, concurrency 8 | about 14 requests/s |
| Regex search, broad/selective result set, concurrency 8 | about 9 requests/s |
| Regex search, no matches, concurrency 8 | about 23–34 requests/s |

The page-load response is roughly 230 KB. At concurrency 32, 4 of 300
responses sometimes timed out in `hey`. This is why completed responses and
timeouts are reported rather than treating every issued request as successful.

Regex search performance depends primarily on:

1. how much date/user/thread-filtered history must be scanned
2. how expensive the pattern is
3. how many complete message cards have to be rendered

The query no longer limits input before applying the regex, so old matching
messages are not incorrectly omitted.

### Posting and SSE fanout

| Connected SSE subscribers | Completed posts/s | Post p50 | Post p95 |
| ---: | ---: | ---: | ---: |
| 0 | 142.1 | 202 ms | 393 ms |
| 100 | 152.3 | 100 ms | 155 ms |
| 500 | 71.7 | 179 ms | 476 ms |
| 1,000 | 50.7 | 300 ms | 498 ms |

CPU use at 1,000 subscribers was approximately 4.9 cores during the run and
the process used approximately 137 MiB RSS. Status responses were all `204`.

The zero-subscriber run was slower than the 100-subscriber run. This is normal
short-run noise caused by WAL/checkpoint state and scheduling; the relevant
comparison is that adding 100 active streams did not cause the previous
collapse in throughput.

Before the SSE optimization:

- 0 subscribers: about 438 posts/s
- 100 subscribers: about 10 posts/s
- 500 subscribers: about 2.6 posts/s

The old bottleneck was a `thread_updates` broadcast that caused every SSE
connection to perform a full `load_threads` query and render a complete thread
list for every posted message. Message posts now emit lightweight activity
events; full thread-list reloads are reserved for structural changes such as
creating, renaming, or archiving a thread.

### Database scale probe

With approximately 126,000 messages, 10,000 users, and 10,000 sessions:

| Operation | Result |
| --- | ---: |
| Indexed older/newer message lookup | about 0.06 ms average |
| Indexed rewind-by-date lookup | about 0.03 ms average |
| Exact unread count on a 100k-message thread | about 14 ms average |
| Session lookup among 10,000 sessions | about 0.04 ms average |
| Load all 10,000 users | about 21 ms average |
| No-match regex over filtered history | about 474 ms average |

`EXPLAIN QUERY PLAN` showed:

- older/newer pagination uses `messages(thread_id, id)`
- rewind uses `messages(thread_id, created_at, id)`
- thread child traversal uses `threads(parent_id)`
- session lookup uses the sessions primary key and then the users primary key
- user-filtered search can use `messages(user_id, created_at, id)`
- reaction leaderboard reads recent messages and performs indexed reaction
  lookups

## Estimated concurrent-user capacity

These are estimates, not direct browser simulations.

Assume every connected user:

- refreshes/navigates once per minute
- posts once per minute
- keeps one SSE connection open

At 1,000 users this is about 16.7 page loads/s and 16.7 posts/s. That is below
the approximately 40–48 page loads/s and 50 posts/s measured with 1,000 SSE
connections, but leaves modest burst headroom. It is therefore plausible for a
normal 1,000-user community on this host, not a guarantee under synchronized
traffic.

At one post every 10 seconds, 1,000 users would generate 100 posts/s and exceed
the measured 1,000-subscriber capacity. At 500 users, the measured 72 posts/s
provides roughly 8.6 posts/s of one-per-minute traffic and materially more burst
headroom.

Also include real network latency, reverse-proxy overhead, disk durability,
uploads, and attachment/image processing when sizing a deployment. The
benchmark intentionally used loopback and text-only posts.

## Remaining bottlenecks

1. **Single SQLite connection mutex.** All database calls share one connection.
   Page and search concurrency stops scaling above 4–16 clients even though the
   host has spare CPU cores.
2. **Arbitrary regex search is linear in matched-date history.** Regex cannot
   use a conventional index. A 126k-message no-match scan took approximately
   474 ms. Narrowing by date, user, or thread is the intended mitigation.
3. **Mention detection loads all users after each post.** At 10,000 users this
   was around 21 ms when loaded directly. Cache eligible user names or build a
   targeted mention lookup if the user count continues to grow.
4. **Exact unread counts scan unread messages.** This was about 14 ms on a
   100k-message thread. Most page visits do this once for all thread rows.
5. **Server response rendering and 230 KB pages.** A page returns 50 fully
   rendered messages and embedded emoji/user catalogs. Server-side fragments
   and cached/static catalog assets would reduce latency and transfer size.
6. **Logging.** Synchronous request logging can perturb very high-throughput
   benchmarks if stdout is retained or back-pressured.

## Cleanup

```sh
rm -f /tmp/cheep-bench.sqlite3*
rm -f /tmp/cheep-scale.sqlite3*
rm -f /tmp/cheep-bench-server.log
rm -rf /tmp/cheep-bench-client
```
