#![allow(dead_code)]

#[path = "../src/db.rs"]
mod db;

use std::{
    error::Error,
    path::PathBuf,
    time::{Duration, Instant},
};

fn timed<T>(rounds: usize, mut operation: impl FnMut() -> T) -> (Duration, T) {
    let mut total = Duration::ZERO;
    let mut result = None;
    for _ in 0..rounds {
        let started = Instant::now();
        result = Some(operation());
        total += started.elapsed();
    }
    (total / rounds as u32, result.unwrap())
}

fn main() -> Result<(), Box<dyn Error>> {
    let path = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("cheep-db-benchmark.sqlite3"));
    let _ = std::fs::remove_file(&path);
    let admin = db::BootstrapAdmin {
        name: "Benchmark Admin".into(),
        email: "benchmark@example.test".into(),
        password: "benchmark-password".into(),
    };
    let connection = db::open_database(&path, Some(&admin))?;
    db::seed_test_database(&connection)?;
    let user_id: i64 = connection.query_row(
        "SELECT id FROM users WHERE id != 1 ORDER BY id LIMIT 1",
        [],
        |row| row.get(0),
    )?;
    let thread_id: i64 = connection.query_row(
        "SELECT id FROM threads WHERE id != 1 ORDER BY last_message_id DESC LIMIT 1",
        [],
        |row| row.get(0),
    )?;
    let message_id: i64 = connection.query_row(
        "SELECT MAX(id) FROM messages WHERE thread_id = ?1",
        [thread_id],
        |row| row.get(0),
    )?;

    let (latest, result) = timed(100, || {
        db::load_messages(&connection, user_id, thread_id, None, 50)
    });
    let result = result?;
    assert_eq!(result.len(), 50);
    let (single, result) = timed(500, || db::load_message(&connection, user_id, message_id));
    let result = result?;
    assert!(result.is_some());
    let (threads, result) = timed(100, || db::load_threads(&connection, user_id));
    let result = result?;
    assert!(!result.is_empty());
    let (activity, result) = timed(500, || {
        db::load_thread_activity(&connection, user_id, thread_id)
    });
    let result = result?;
    assert!(result.is_some());
    db::save_push_subscription(&connection, user_id, "https://push.example/benchmark", "{}")?;
    db::set_thread_notification_preference(
        &connection,
        user_id,
        thread_id,
        db::ThreadNotificationPreference::Watching,
    )?;
    let (notification, result) = timed(500, || {
        db::notification_recipient_ids(&connection, "benchmark", thread_id, 1)
            .and_then(|recipients| db::load_push_subscriptions(&connection, &recipients))
    });
    let result = result?;
    assert_eq!(result, ["{}"]);
    let (react, result) = timed(500, || {
        db::toggle_reaction(&connection, message_id, user_id, 1)
    });
    result?;
    let posts: Vec<_> = (0..32)
        .map(|index| db::MessagePost {
            thread_id,
            user_id,
            content: format!("benchmark post {index}"),
        })
        .collect();
    let (batch, result) = timed(20, || db::insert_messages_batch(&connection, &posts));
    let result = result?;
    assert_eq!(result.len(), 32);

    println!("seeded database: {}", path.display());
    for (name, elapsed) in [
        ("load latest 50 messages", latest),
        ("load one message", single),
        ("load thread list", threads),
        ("load thread activity", activity),
        ("resolve notification recipients", notification),
        ("toggle reaction", react),
        ("insert 32-post batch", batch),
    ] {
        println!(
            "{name}: {:.3} ms ({:.3} us, {})",
            elapsed.as_secs_f64() * 1_000.0,
            elapsed.as_secs_f64() * 1_000_000.0,
            if elapsed < Duration::from_millis(1) {
                "sub-1ms"
            } else {
                "over-1ms"
            }
        );
    }
    println!("note: insert timings include a full transaction/fsync batch, not HTTP/SSE work");
    Ok(())
}
