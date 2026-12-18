use axum::{
    extract::{Query, State},
    http::HeaderMap,
    response::{Html, IntoResponse, Redirect, Response},
};
use chrono::{Datelike, Duration, NaiveDate, Utc};
use regex::{Regex, RegexBuilder};
use rusqlite::params;
use serde::Deserialize;

use crate::{
    AppError, AppState,
    auth::current_user,
    db::{self, SearchResult},
    db_call, html,
};

#[derive(Deserialize)]
pub struct SearchQuery {
    q: Option<String>,
    mode: Option<String>,
    from: Option<String>,
    to: Option<String>,
    preset: Option<String>,
    user: Option<String>,
    thread: Option<String>,
}

fn parse_ids(value: Option<&str>) -> Result<Vec<i64>, AppError> {
    value
        .map(|value| {
            value
                .split(',')
                .filter(|item| !item.is_empty())
                .map(|item| {
                    item.parse::<i64>()
                        .map_err(|_| AppError::bad_request("invalid search filter"))
                })
                .collect()
        })
        .transpose()
        .map(Option::unwrap_or_default)
}

fn parse_date(value: &str) -> Result<NaiveDate, AppError> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|_| AppError::bad_request("invalid date"))
}

fn resolve_range(
    preset: &str,
    from: Option<&str>,
    to: Option<&str>,
) -> Result<(String, String), AppError> {
    let today = Utc::now().date_naive();
    let (from, to) = match preset {
        "today" => (today, today),
        "week" => (
            today - Duration::days(today.weekday().num_days_from_monday() as i64),
            today,
        ),
        "month" => (today.with_day(1).unwrap_or(today), today),
        "year" => (today.with_ordinal(1).unwrap_or(today), today),
        "all" => (NaiveDate::from_ymd_opt(1970, 1, 1).unwrap_or(today), today),
        "custom" => (
            parse_date(from.ok_or_else(|| AppError::bad_request("missing start date"))?)?,
            parse_date(to.ok_or_else(|| AppError::bad_request("missing end date"))?)?,
        ),
        "30days" => (today - Duration::days(30), today),
        _ => return Err(AppError::bad_request("invalid date preset")),
    };
    if from > to {
        return Err(AppError::bad_request("invalid date range"));
    }
    Ok((from.to_string(), to.to_string()))
}

fn search_regex(
    db: &rusqlite::Connection,
    regex: &Regex,
    from: &str,
    to: &str,
    users: &[i64],
    threads: &[i64],
) -> rusqlite::Result<Vec<SearchResult>> {
    let mut statement = db.prepare(
        "SELECT messages.id, messages.thread_id, threads.name,
                messages.user_id, CASE WHEN messages.is_system = 1 THEN 'System' ELSE COALESCE(users.name, 'Legacy') END,
                users.picture, messages.created_at, messages.content,
                messages.attachments,
                COALESCE((
                    SELECT json_group_array(json_object(
                        'emoji_id', emojis.id, 'name', emojis.name,
                        'unicode', emojis.unicode, 'filename', emojis.filename,
                        'count', reaction_counts.count,
                        'reactors', (
                            SELECT json_group_array(json_object(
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
         WHERE messages.created_at >= ?1
           AND messages.created_at < date(?2, '+1 day')
           AND (?3 = '[]' OR messages.user_id IN (SELECT value FROM json_each(?3)))
           AND (?4 = '[]' OR messages.thread_id IN (SELECT value FROM json_each(?4)))
         ORDER BY messages.id DESC
         LIMIT 100",
    )?;
    let users = serde_json::to_string(users).unwrap_or_else(|_| "[]".into());
    let threads = serde_json::to_string(threads).unwrap_or_else(|_| "[]".into());
    let rows = statement.query_map(
        params![from, to, users, threads],
        crate::db::search_result_from_row,
    )?;
    let mut results = Vec::new();
    for result in rows {
        let result = result?;
        if regex.is_match(&result.message.content) {
            results.push(result);
        }
    }
    Ok(results)
}

fn search_fulltext(
    db: &rusqlite::Connection,
    query: &str,
    from: &str,
    to: &str,
    users: &[i64],
    threads: &[i64],
) -> rusqlite::Result<Vec<SearchResult>> {
    let mut statement = db.prepare(
        "SELECT messages.id, messages.thread_id, threads.name,
                messages.user_id, CASE WHEN messages.is_system = 1 THEN 'System' ELSE COALESCE(users.name, 'Legacy') END,
                users.picture, messages.created_at, messages.content,
                messages.attachments,
                COALESCE((
                    SELECT json_group_array(json_object(
                        'emoji_id', emojis.id, 'name', emojis.name,
                        'unicode', emojis.unicode, 'filename', emojis.filename,
                        'count', reaction_counts.count,
                        'reactors', (
                            SELECT json_group_array(json_object(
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
         FROM messages_fts
         JOIN messages ON messages.id = messages_fts.rowid
         JOIN threads ON threads.id = messages.thread_id
         LEFT JOIN users ON users.id = messages.user_id
         WHERE messages_fts MATCH ?1
           AND messages.created_at >= ?2
           AND messages.created_at < date(?3, '+1 day')
           AND (?4 = '[]' OR messages.user_id IN (SELECT value FROM json_each(?4)))
           AND (?5 = '[]' OR messages.thread_id IN (SELECT value FROM json_each(?5)))
         ORDER BY messages.id DESC
         LIMIT 100",
    )?;
    let users = serde_json::to_string(users).unwrap_or_else(|_| "[]".into());
    let threads = serde_json::to_string(threads).unwrap_or_else(|_| "[]".into());
    let rows = statement.query_map(
        params![query, from, to, users, threads],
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
    let mode = query.mode.unwrap_or_else(|| "regex".into());
    let preset = query.preset.unwrap_or_else(|| "30days".into());
    let (from, to) = resolve_range(&preset, query.from.as_deref(), query.to.as_deref())?;
    let selected_users = parse_ids(query.user.as_deref())?;
    let selected_threads = parse_ids(query.thread.as_deref())?;
    if mode != "regex" && mode != "fulltext" {
        return Err(AppError::bad_request("invalid search mode"));
    }
    let results = run_search(
        &state,
        &q,
        &mode,
        &from,
        &to,
        &selected_users,
        &selected_threads,
    )
    .await?;
    let emojis = db_call(&state, db::load_emojis).await?;
    let custom_emojis = db_call(&state, db::load_custom_emojis).await?;
    let users = db_call(&state, db::load_users).await?;
    let user_id = user.id;
    let threads = db_call(&state, move |db| db::load_threads(db, user_id)).await?;

    Ok(Html(html::render_search(
        &html::SearchRenderContext {
            user: &user,
            q: &q,
            mode: &mode,
            preset: &preset,
            from: &from,
            to: &to,
            emojis: &emojis,
            custom_emojis: &custom_emojis,
            users: &users,
            threads: &threads,
            selected_users: &selected_users,
            selected_threads: &selected_threads,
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
    let mode = query.mode.unwrap_or_else(|| "regex".into());
    let preset = query.preset.unwrap_or_else(|| "30days".into());
    let (from, to) = resolve_range(&preset, query.from.as_deref(), query.to.as_deref())?;
    let selected_users = parse_ids(query.user.as_deref())?;
    let selected_threads = parse_ids(query.thread.as_deref())?;
    let results = run_search(
        &state,
        &q,
        &mode,
        &from,
        &to,
        &selected_users,
        &selected_threads,
    )
    .await?;
    let custom_emojis = db_call(&state, db::load_custom_emojis).await?;
    Ok(Html(html::render_search_results(
        &results,
        &q,
        &mode,
        &user,
        &custom_emojis,
    ))
    .into_response())
}

async fn run_search(
    state: &AppState,
    q: &str,
    mode: &str,
    from: &str,
    to: &str,
    users: &[i64],
    threads: &[i64],
) -> Result<Vec<SearchResult>, AppError> {
    if mode != "regex" && mode != "fulltext" {
        return Err(AppError::bad_request("invalid search mode"));
    }
    if q.trim().is_empty() {
        return Ok(Vec::new());
    }
    if mode == "regex" {
        let regex = RegexBuilder::new(q)
            .case_insensitive(true)
            .build()
            .map_err(|_| AppError::bad_request("invalid regular expression"))?;
        let from = from.to_owned();
        let to = to.to_owned();
        let users = users.to_vec();
        let threads = threads.to_vec();
        db_call(state, move |db| {
            search_regex(db, &regex, &from, &to, &users, &threads)
        })
        .await
    } else {
        let query = q.to_owned();
        let from = from.to_owned();
        let to = to.to_owned();
        let users = users.to_vec();
        let threads = threads.to_vec();
        db_call(state, move |db| {
            search_fulltext(db, &query, &from, &to, &users, &threads)
        })
        .await
    }
}
