use axum::{
    extract::{Query, State},
    http::HeaderMap,
    response::{Html, IntoResponse, Redirect, Response},
};
use chrono::{DateTime, Duration, Months, NaiveDate, Utc};
use regex::RegexBuilder;
use rusqlite::params;
use serde::Deserialize;

use crate::{
    AppError, AppState,
    auth::current_user,
    db::{self, SearchResult},
    db_call, db_search, html,
};

#[derive(Deserialize)]
pub struct SearchQuery {
    q: Option<String>,
    from: Option<String>,
    to: Option<String>,
    preset: Option<String>,
    user: Option<String>,
    thread: Option<String>,
    sort: Option<String>,
    dir: Option<String>,
    offset: Option<i64>,
}

fn parse_ids(value: Option<&str>) -> Result<Option<Vec<i64>>, AppError> {
    match value {
        None | Some("*") => Ok(None),
        Some(value) => value
            .split(',')
            .filter(|item| !item.is_empty())
            .map(|item| {
                item.parse::<i64>()
                    .map_err(|_| AppError::bad_request("invalid search filter"))
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Some),
    }
}

fn parse_date(value: &str) -> Result<NaiveDate, AppError> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|_| AppError::bad_request("invalid date"))
}

fn resolve_range(
    preset: &str,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<(String, String), AppError> {
    resolve_range_at(preset, from, to, Utc::now())
}

fn resolve_range_at(
    preset: &str,
    from: Option<&str>,
    to: Option<&str>,
    now: DateTime<Utc>,
) -> Result<(String, String), AppError> {
    let timestamp = |date: DateTime<Utc>| date.format("%Y-%m-%d %H:%M:%S").to_string();
    let end = timestamp(now + Duration::seconds(1));
    let start = match preset {
        "today" => timestamp(now - Duration::hours(24)),
        "week" => timestamp(now - Duration::weeks(1)),
        "month" => timestamp(
            now.checked_sub_months(Months::new(1))
                .ok_or_else(|| AppError::bad_request("invalid date range"))?,
        ),
        "year" => timestamp(
            now.checked_sub_months(Months::new(12))
                .ok_or_else(|| AppError::bad_request("invalid date range"))?,
        ),
        "30days" => timestamp(now - Duration::days(30)),
        "all" => return Ok(("0000-01-01".into(), "9999-12-31 23:59:59.999".into())),
        "custom" => {
            let start =
                parse_date(from.ok_or_else(|| AppError::bad_request("missing start date"))?)?;
            let end = parse_date(to.ok_or_else(|| AppError::bad_request("missing end date"))?)?;
            if start > end {
                return Err(AppError::bad_request("invalid date range"));
            }
            let next_day = end
                .succ_opt()
                .ok_or_else(|| AppError::bad_request("invalid date range"))?;
            return Ok((start.to_string(), next_day.to_string()));
        }
        _ => return Err(AppError::bad_request("invalid date preset")),
    };
    Ok((start, end))
}

fn search_regex(
    db: &rusqlite::Connection,
    regex: &str,
    from: &str,
    to: &str,
    users: Option<&[i64]>,
    threads: Option<&[i64]>,
    sort: &str,
    descending: bool,
    offset: i64,
) -> rusqlite::Result<Vec<SearchResult>> {
    let order = match sort {
        "thread" => "threads.name COLLATE NOCASE",
        "author" => "COALESCE(users.name, 'System') COLLATE NOCASE",
        _ => "messages.created_at",
    };
    let direction = if descending { "DESC" } else { "ASC" };
    let mut statement = db.prepare(&format!(
        "SELECT messages.id, messages.thread_id, threads.name,
                messages.user_id, COALESCE(users.name, 'System'),
                users.picture, messages.created_at, messages.content,
                messages.attachments,
                COALESCE((
                    SELECT json_group_array(json_object(
                        'emoji_id', emojis.id, 'name', emojis.name,
                        'unicode', emojis.unicode, 'filename', emojis.filename,
                        'count', reaction_counts.count,
                        'reactors', (
                            SELECT json_group_array(json_object(
                                'id', users.id,
                                'name', users.name,
                                'picture', users.picture
                            ))
                            FROM reactions AS reactor_reactions
                            JOIN users ON users.id = reactor_reactions.user_id
                            WHERE reactor_reactions.message_id = messages.id
                              AND reactor_reactions.emoji_id = reaction_counts.emoji_id
                        )
                    ))
                    FROM (
                        SELECT emoji_id, COUNT(*) AS count
                        FROM reactions
                        WHERE message_id = messages.id
                        GROUP BY emoji_id
                    ) AS reaction_counts
                    JOIN emojis ON emojis.id = reaction_counts.emoji_id
                ), '[]')
         FROM messages JOIN threads ON threads.id = messages.thread_id
         LEFT JOIN users ON users.id = messages.user_id
         WHERE messages.deleted_at IS NULL
           AND messages.created_at >= ?1
           AND messages.created_at < ?2
           AND (?3 = 0 OR messages.user_id IN (SELECT value FROM json_each(?4)))
           AND (?5 = 0 OR messages.thread_id IN (SELECT value FROM json_each(?6)))
           AND regexp(?7, messages.content)
         ORDER BY {order} {direction}, messages.id DESC
         LIMIT 50 OFFSET ?8"
    ))?;
    let users_json = users
        .map(|ids| serde_json::to_string(ids).unwrap_or_else(|_| "[]".into()))
        .unwrap_or_else(|| "[]".into());
    let threads_json = threads
        .map(|ids| serde_json::to_string(ids).unwrap_or_else(|_| "[]".into()))
        .unwrap_or_else(|| "[]".into());
    let users_active = i64::from(users.is_some());
    let threads_active = i64::from(threads.is_some());
    let rows = statement.query_map(
        params![
            from,
            to,
            users_active,
            users_json,
            threads_active,
            threads_json,
            regex,
            offset
        ],
        crate::db::search_result_from_row,
    )?;
    rows.collect()
}

pub async fn search(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<SearchQuery>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };

    let q = query.q.unwrap_or_default();
    let preset = query.preset.unwrap_or_else(|| "all".into());
    let sort = query.sort.unwrap_or_else(|| "date".into());
    let dir = query.dir.unwrap_or_else(|| "desc".into());
    let (from, to) = resolve_range(&preset, query.from.as_deref(), query.to.as_deref())?;
    let today = Utc::now().date_naive();
    let custom_from = query
        .from
        .unwrap_or_else(|| (today - Duration::days(30)).to_string());
    let custom_to = query.to.unwrap_or_else(|| today.to_string());
    let selected_users = parse_ids(query.user.as_deref())?;
    let selected_threads = parse_ids(query.thread.as_deref())?;
    let results = run_search(
        &state,
        &q,
        &from,
        &to,
        selected_users.as_deref(),
        selected_threads.as_deref(),
        &sort,
        dir == "desc",
        0,
    )
    .await?;
    let custom_emojis = state.emoji_catalog()?;
    let users = db_call(&state, db::load_users).await?;
    let user_id = user.id;
    let threads = db_call(&state, move |db| db::load_threads(db, user_id)).await?;

    Ok(Html(html::render_search(
        &html::SearchRenderContext {
            user: &user,
            q: &q,
            from: &custom_from,
            to: &custom_to,
            preset: &preset,
            custom_emojis: &custom_emojis,
            users: &users,
            threads: &threads,
            selected_users: selected_users.as_deref(),
            selected_threads: selected_threads.as_deref(),
            sort: &sort,
            dir: &dir,
        },
        &results,
    ))
    .into_response())
}

pub async fn search_results(
    State(state): State<AppState>,
    headers: HeaderMap,
    Query(query): Query<SearchQuery>,
) -> Result<Response, AppError> {
    let Some(user) = current_user(&state, &headers).await? else {
        return Ok(Redirect::to("/").into_response());
    };
    let q = query.q.unwrap_or_default();
    let quick = headers
        .get("hx-target")
        .and_then(|value| value.to_str().ok())
        == Some("quick-results");
    if quick && q.trim().is_empty() {
        return Ok(Html(String::new()).into_response());
    }
    let preset = query.preset.unwrap_or_else(|| "all".into());
    let sort = query.sort.unwrap_or_else(|| "date".into());
    let dir = query.dir.unwrap_or_else(|| "desc".into());
    let (from, to) = resolve_range(&preset, query.from.as_deref(), query.to.as_deref())?;
    let selected_users = parse_ids(query.user.as_deref())?;
    let selected_threads = parse_ids(query.thread.as_deref())?;
    let results = run_search(
        &state,
        &q,
        &from,
        &to,
        selected_users.as_deref(),
        selected_threads.as_deref(),
        &sort,
        dir == "desc",
        query.offset.unwrap_or(0).max(0),
    )
    .await?;
    let custom_emojis = state.emoji_catalog()?;
    let body = if quick {
        html::render_search_results(&results, &q, &user, &custom_emojis)
    } else {
        html::render_search_rows(
            &results,
            &q,
            &user,
            &custom_emojis,
            query.offset.unwrap_or(0).max(0) + 50,
            results.len() == 50,
        )
    };
    Ok(Html(body).into_response())
}

async fn run_search(
    state: &AppState,
    q: &str,
    from: &str,
    to: &str,
    users: Option<&[i64]>,
    threads: Option<&[i64]>,
    sort: &str,
    descending: bool,
    offset: i64,
) -> Result<Vec<SearchResult>, AppError> {
    let query = if q.trim().is_empty() { ".*" } else { q };
    let regex = RegexBuilder::new(query)
        .case_insensitive(true)
        .build()
        .map_err(|_| AppError::bad_request("invalid regular expression"))?;
    let from = from.to_owned();
    let to = to.to_owned();
    let users = users.map(<[i64]>::to_vec);
    let threads = threads.map(<[i64]>::to_vec);
    let pattern = regex.as_str().to_owned();
    let sort = sort.to_owned();
    db_search(state, move |db| {
        search_regex(
            db,
            &pattern,
            &from,
            &to,
            users.as_deref(),
            threads.as_deref(),
            &sort,
            descending,
            offset,
        )
    })
    .await
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::TimeZone;
    use rusqlite::functions::FunctionFlags;

    #[test]
    fn rolling_ranges_use_current_time_and_calendar_months() {
        let now = Utc.with_ymd_and_hms(2024, 3, 31, 12, 30, 0).unwrap();
        assert_eq!(
            resolve_range_at("today", None, None, now).unwrap(),
            ("2024-03-30 12:30:00".into(), "2024-03-31 12:30:01".into())
        );
        assert_eq!(
            resolve_range_at("week", None, None, now).unwrap().0,
            "2024-03-24 12:30:00"
        );
        assert_eq!(
            resolve_range_at("month", None, None, now).unwrap().0,
            "2024-02-29 12:30:00"
        );
        assert_eq!(
            resolve_range_at("year", None, None, now).unwrap().0,
            "2023-03-31 12:30:00"
        );
    }

    #[test]
    fn custom_range_includes_the_end_date_and_rejects_invalid_ranges() {
        let now = Utc.with_ymd_and_hms(2024, 3, 31, 12, 30, 0).unwrap();
        assert_eq!(
            resolve_range_at("custom", Some("2024-02-28"), Some("2024-02-29"), now).unwrap(),
            ("2024-02-28".into(), "2024-03-01".into())
        );
        assert!(resolve_range_at("custom", Some("2024-03-01"), Some("2024-02-29"), now).is_err());
        assert!(resolve_range_at("custom", None, Some("2024-02-29"), now).is_err());
    }

    #[test]
    fn date_search_sorts_by_timestamp_and_respects_exclusive_end() {
        let db = rusqlite::Connection::open_in_memory().unwrap();
        db.create_scalar_function("regexp", 2, FunctionFlags::SQLITE_UTF8, |_| Ok(true))
            .unwrap();
        db.execute_batch(
            "CREATE TABLE threads (id INTEGER, name TEXT);
             CREATE TABLE users (id INTEGER, name TEXT, picture TEXT);
             CREATE TABLE messages (id INTEGER, thread_id INTEGER, user_id INTEGER,
                 created_at TEXT, content TEXT, attachments TEXT, deleted_at TEXT);
             CREATE TABLE reactions (message_id INTEGER, user_id INTEGER, emoji_id INTEGER);
             CREATE TABLE emojis (id INTEGER, name TEXT, unicode TEXT, filename TEXT);
             INSERT INTO threads VALUES (1, 'Birds');
             INSERT INTO users VALUES (1, 'Wren', NULL);
             INSERT INTO messages VALUES
                 (1, 1, 1, '2024-03-02 12:00:00', 'later', '[]', NULL),
                 (2, 1, 1, '2024-03-01 12:00:00', 'earlier', '[]', NULL),
                 (3, 1, 1, '2024-03-03 00:00:00', 'outside', '[]', NULL);
             INSERT INTO emojis VALUES (1, 'bird', '🐦', NULL);
             INSERT INTO reactions VALUES (1, 1, 1);",
        )
        .unwrap();
        let results = search_regex(
            &db,
            ".*",
            "2024-03-01",
            "2024-03-03",
            None,
            None,
            "date",
            true,
            0,
        )
        .unwrap();
        assert_eq!(
            results.iter().map(|result| result.id).collect::<Vec<_>>(),
            vec![1, 2]
        );
        assert_eq!(results[0].message.reactions[0].reactors[0].id, 1);
    }
}
