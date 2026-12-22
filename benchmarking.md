# Benchmarking Cheep

This document describes the release-mode scale tests for the current Cheep
snapshot and provides enough detail to repeat them. Treat throughput figures as
measurements for the stated host and dataset, not as portable guarantees.

## Current database-path results (2026-12-22)

The release build uses a read pool sized to available cores with a minimum of
two workers. Regex searches enter that pool through a semaphore limited to one
fewer permit than the pool size, reserving at least one reader for interactive
traffic. A separate single-connection pool serializes writes. Message inserts and
live-message SSE output are batched at 32 items or 25 ms. Every connection uses
WAL, normal synchronous mode, a 4 MiB page cache, and a 5 second busy timeout.

Run the focused seeded-database benchmark with:

```sh
cargo run --release --example db_benchmark -- /tmp/cheep-db-benchmark.sqlite3
```

On the six-logical-CPU development host, with 22,000 seeded messages:

| Operation | Average |
| --- | ---: |
| Load latest 50 messages, including reactions and attachments | 0.202 ms |
| Load one message | 0.048 ms |
| Load thread list with exact unread counts | 0.957 ms |
| Load one thread's activity | 0.135 ms |
| Resolve a watching-thread notification and load subscriptions | 0.022 ms |
| Toggle a reaction | 0.020 ms |
| Insert and commit a 32-message batch | 0.250 ms |

The write measurement includes the transaction and SQLite durability boundary,
but not HTTP, upload processing, rendering, SSE fanout, or external web-push
delivery. The thread-list result is close to the 1 ms target on this host and
represents an all-unread worst case: normal clients with a recent `last_seen`
position inspect substantially fewer rows. The `(thread_id, id, user_id)`
partial index keeps this unread scan covering and independent of older live
history.

## Test environment

- Linux, 6 logical CPUs reported by `nproc`, 7.7 GiB RAM
- Release profile: LTO, one codegen unit, stripped binary
- Rust/Cargo release build
- SQLite, one read worker per core and one serialized write worker
- Loopback networking on the same machine (`127.0.0.1`)
- Seed data: 22,000 message-producing inserts across 11 bird-themed threads,
  plus the General thread, 22 users, 12 threads, and standard emoji
- Each endpoint case starts from a freshly seeded database unless the posting
  case explicitly adds messages.

The authenticated thread page is approximately 120 KB because it contains 50
rendered messages and the emoji/user catalogs. Response rendering and transfer
matter much more than the sub-millisecond database lookups.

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

- approximately 123,000 total messages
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

## Current measured findings

### Endpoint throughput

These measurements used loopback HTTP, a fresh 22,000-message seed, and the
current six-core pool split.

| Workload | Requests/s | p50 | p95 |
| --- | ---: | ---: | ---: |
| Latest thread, concurrency 1 | 354 | 2.7 ms | 3.2 ms |
| Latest thread, concurrency 8 | 1,284 | 6.0 ms | 8.3 ms |
| Latest thread, concurrency 32 | 1,194 | 25.6 ms | 29.9 ms |
| Middle-history target, concurrency 16 | 1,056 | 14.3 ms | 16.6 ms |
| Matching regex search, concurrency 8 | 622 | 12.5 ms | 13.7 ms |
| No-match regex search, concurrency 8 | 145 | 54.9 ms | 56.6 ms |
| Text post, concurrency 32 | 2,062 | 13.3 ms | 24.7 ms |

All requests completed successfully with the expected status codes. The
120 KB thread response, not database latency, is the main page-load cost at
these rates.

Regex latency depends on the selected date/user/thread range, pattern cost, and
number of rendered results. Searches use the read pool under a semaphore sized
to `pool_size - 1`, so concurrent searches cannot consume the final interactive
reader. Under a simultaneous eight-client thread load and eight-client
no-match search load, thread p50 was 7.1 ms and p95 was 10.7 ms; this is about a
20% p50 increase from the isolated thread result and remained responsive.
Search still shares CPU capacity with the rest of the process, so isolation
prevents pool starvation rather than eliminating CPU contention.

### Posting and SSE fanout

| Connected SSE subscribers | Completed posts/s | Post p50 | Post p95 |
| ---: | ---: | ---: | ---: |
| 100 | 441 | 34.6 ms | 38.1 ms |
| 500 | 262 | 59.5 ms | 69.4 ms |
| 1,000 | 165 | 96.2 ms | 110.8 ms |

These runs used 200 posts at 100 and 500 subscribers and 150 posts at 1,000
subscribers, with 16 concurrent writers and no failed requests. Posts were
text-only, which excludes upload streaming, image processing, and external
web-push delivery.

Each post waits for the next 32-item/25 ms database batch boundary, then emits
the rendered live-message event and lightweight thread activity. The SSE
batcher groups messages by thread and event type before broadcasting, and
per-subscriber thread-list queries are not performed for ordinary posts.

### Database scale probe

With approximately 123,000 messages, 10,000 users, and 10,000 sessions:

| Operation | Average |
| --- | ---: |
| Indexed older/newer message lookup | 0.013–0.015 ms |
| Indexed rewind-by-date lookup | 0.0048 ms |
| Exact unread count on an all-unread 100k-message thread | 3.25 ms |
| Session lookup among 10,000 sessions | 0.0044 ms |
| Load all 10,000 users | 5.21 ms |
| No-match regex over filtered history | 77.6 ms |

The message indexes support:

- older/newer pagination with `messages(thread_id, id, user_id)` over live rows
- rewind with `messages(thread_id, created_at, id)`
- user-filtered search with `messages(user_id, created_at, id)`
- thread child traversal with `threads(parent_id)`
- session lookup with the sessions primary key
- notification subscription lookup by user

Unread counting is proportional to unread messages, not the full thread
history, and the partial covering index avoids table lookups. It is under 1 ms
on the 22,000-message standard seed and 3.25 ms in the intentionally all-unread
100k-message scale case.

## Estimated concurrent-user capacity

These are capacity estimates, not direct browser simulations.

For 1,000 connected users, one page load and one post per user per minute
produce approximately 16.7 page loads/s and 16.7 posts/s. The measured
1,000-subscriber run handled 165 posts/s, so that mixed request rate has
substantial headroom on this six-core host. The isolated thread endpoint
handled over 1,100 requests/s at concurrency 32.

Even at one post per user every 10 seconds, 1,000 users would generate about
100 posts/s, below the measured 165 posts/s at 1,000 SSE subscribers. That
estimate excludes synchronized bursts, uploads, external push delivery, reverse
proxies, and network latency.

Capacity above 1,000 simultaneous SSE clients has not been validated here.
The estimates also assume browser clients keep one connection and do not
refresh repeatedly or trigger large uploads and searches in lockstep.

## Current constraints

1. **Response rendering and catalog size.** Thread pages render 50 messages
   and load the complete emoji and user catalogs. User catalogs are approximately
   linear in user count; loading 10,000 users took 5.21 ms and increases the
   response payload.
2. **Exact unread counts.** Counts scale with the unread window. The covering
   live-message index keeps this bounded by unread rows, but a thread with
   100,000 entirely unread messages measured 3.25 ms at query level.
3. **Single write serialization.** All writes use one SQLite worker. Post
   inserts are batched, while reactions, read positions, subscriptions, and
   administrative writes serialize through the same connection.
4. **Mention and watching recipient selection.** Recipient selection currently
   evaluates active users for each posted message. It runs asynchronously after
   the post response and is not a response-latency bottleneck, but user count
   determines its upper-bound work.
5. **Regex CPU use.** Full regex search is linear in the filtered candidate
   set. A semaphore permits at most one fewer concurrent search than the read
   pool size, preventing connection-pool starvation of interactive reads;
   searches can still consume substantial CPU and add modest latency under load.
6. **Operational logging.** Synchronous request logs can perturb benchmarks or
   block if stdout is retained and back-pressured.
7. **Benchmark scope.** The measurements use loopback, text posts, and no
   reverse proxy. Uploads, image processing, mobile networks, disk failure, and
   external push-service behavior are not represented.

## Cleanup

```sh
rm -f /tmp/cheep-bench.sqlite3*
rm -f /tmp/cheep-scale.sqlite3*
rm -f /tmp/cheep-bench-server.log
rm -rf /tmp/cheep-bench-client
```
