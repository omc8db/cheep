use axum::{
    extract::{Query, State},
    http::HeaderMap,
    response::{Html, IntoResponse, Redirect, Response},
};
use chrono::{Duration, NaiveDate, Utc};
use regex::{Regex, RegexBuilder};
use rusqlite::params;
use serde::Deserialize;

use crate::{AppError, AppState, auth::current_user, db::SearchResult, db_call, html};

#[derive(Deserialize)]
pub struct SearchQuery {
    q: Option<String>,
    mode: Option<String>,
    from: Option<String>,
    to: Option<String>,
}

fn parse_date(value: &str) -> Result<NaiveDate, AppError> {
    NaiveDate::parse_from_str(value, "%Y-%m-%d").map_err(|_| AppError::bad_request("invalid date"))
}

fn search_regex(
    db: &rusqlite::Connection,
    regex: &Regex,
    from: &str,
    to: &str,
) -> rusqlite::Result<Vec<SearchResult>> {
    let mut statement = db.prepare(
        "SELECT messages.id, messages.thread_id, threads.name,
                messages.created_at, messages.content
         FROM messages JOIN threads ON threads.id = messages.thread_id
         WHERE messages.created_at >= ?1
           AND messages.created_at < date(?2, '+1 day')
         ORDER BY messages.id DESC
         LIMIT 100",
    )?;
    let rows = statement.query_map(params![from, to], |row| {
        Ok(SearchResult {
            id: row.get(0)?,
            thread_id: row.get(1)?,
            thread_name: row.get(2)?,
            created_at: row.get(3)?,
            content: row.get(4)?,
        })
    })?;
    let mut results = Vec::new();
    for result in rows {
        let result = result?;
        if regex.is_match(&result.content) {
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
) -> rusqlite::Result<Vec<SearchResult>> {
    let mut statement = db.prepare(
        "SELECT messages.id, messages.thread_id, threads.name,
                messages.created_at, messages.content
         FROM messages_fts
         JOIN messages ON messages.id = messages_fts.rowid
         JOIN threads ON threads.id = messages.thread_id
         WHERE messages_fts MATCH ?1
           AND messages.created_at >= ?2
           AND messages.created_at < date(?3, '+1 day')
         ORDER BY messages.id DESC
         LIMIT 100",
    )?;
    let rows = statement.query_map(params![query, from, to], |row| {
        Ok(SearchResult {
            id: row.get(0)?,
            thread_id: row.get(1)?,
            thread_name: row.get(2)?,
            created_at: row.get(3)?,
            content: row.get(4)?,
        })
    })?;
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

    let today = Utc::now().date_naive();
    let default_from = (today - Duration::days(30)).format("%Y-%m-%d").to_string();
    let default_to = today.format("%Y-%m-%d").to_string();
    let q = query.q.unwrap_or_default();
    let mode = query.mode.unwrap_or_else(|| "regex".into());
    let from = query.from.unwrap_or(default_from);
    let to = query.to.unwrap_or(default_to);
    if mode != "regex" && mode != "fulltext" {
        return Err(AppError::bad_request("invalid search mode"));
    }
    let from_date = parse_date(&from)?;
    let to_date = parse_date(&to)?;
    if from_date > to_date {
        return Err(AppError::bad_request("invalid date range"));
    }

    let results = if q.trim().is_empty() {
        Vec::new()
    } else if mode == "regex" {
        let query = q.clone();
        let from = from.clone();
        let to = to.clone();
        let regex = RegexBuilder::new(&query)
            .case_insensitive(true)
            .build()
            .map_err(|_| AppError::bad_request("invalid regular expression"))?;
        db_call(&state, move |db| search_regex(db, &regex, &from, &to)).await?
    } else {
        let query = q.clone();
        let from = from.clone();
        let to = to.clone();
        db_call(&state, move |db| search_fulltext(db, &query, &from, &to)).await?
    };

    Ok(Html(html::render_search(&user, &q, &mode, &from, &to, &results)).into_response())
}
