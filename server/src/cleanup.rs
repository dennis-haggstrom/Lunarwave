//! Clean-up suggestions (web UI, Keepers only): films nobody has watched in
//! a long time, biggest first. The server only suggests. A film goes when a
//! Keeper presses the button, and only if it still fits the suggestion then.

use std::collections::HashMap;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tokio::sync::Mutex;

use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::{AppState, now};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/admin/cleanup", get(suggestions))
        .route("/api/admin/cleanup/remove", post(remove))
        .route("/api/admin/cleanup/keep/{id}", put(keep).delete(unkeep))
}

#[derive(Deserialize)]
struct Months {
    months: Option<i64>,
}

fn months(m: Option<i64>) -> i64 {
    m.unwrap_or(6).clamp(1, 60)
}

#[derive(sqlx::FromRow)]
struct Row {
    id: i64,
    title: String,
    year: Option<i64>,
    poster: Option<String>,
    size_bytes: i64,
    added_at: String,
    tmdb_id: Option<i64>,
    last_watched: Option<String>,
    last_by: Option<String>,
    kept: bool,
    on_list: bool,
}

#[derive(Serialize, Clone)]
struct Suggestion {
    id: i64,
    title: String,
    year: Option<i64>,
    poster_url: Option<String>,
    size_bytes: i64,
    /// Sent back when removing, so an id that now means another film is refused.
    added_at: String,
    /// How long the film has been here (Radarr knows about the time before
    /// Palantíri).
    here_since: String,
    /// None: never, as far as Palantíri knows.
    last_watched: Option<String>,
    last_by: Option<String>,
}

#[derive(Serialize)]
struct Suggestions {
    months: i64,
    films: Vec<Suggestion>,
    kept: Vec<Suggestion>,
    /// Films that would be suggested, but are on someone's My list.
    on_lists: i64,
    /// Watching is known from this day on.
    tracking_since: Option<String>,
    /// Nothing fits yet: the first day a film could.
    first_from: Option<String>,
}

/// The day `months` before today, as the start of a timestamp.
async fn cutoff(s: &AppState, months: i64) -> Result<String, ApiError> {
    Ok(sqlx::query_scalar("SELECT date('now', ?)").bind(format!("-{months} months")).fetch_one(&s.db).await?)
}

/// Every film with when it was last watched (by anyone, also partly).
async fn films(s: &AppState) -> Result<Vec<(Row, String)>, ApiError> {
    let rows = sqlx::query_as::<_, Row>(
        "WITH seen AS ( \
           SELECT movie_id AS id, user_id, updated_at AS at FROM progress WHERE watched = 1 OR position_secs > 0 \
           UNION ALL SELECT item_id, user_id, day FROM watch_time WHERE kind = 'movie'), \
         latest AS (SELECT id, user_id, MAX(at) AS at FROM seen GROUP BY id) \
         SELECT m.id, m.title, m.year, m.poster, m.size_bytes, m.added_at, m.tmdb_id, \
           l.at AS last_watched, u.name AS last_by, \
           EXISTS (SELECT 1 FROM cleanup_keep k WHERE k.movie_id = m.id) AS kept, \
           EXISTS (SELECT 1 FROM my_list x WHERE x.kind = 'movie' AND x.item_id = m.id) AS on_list \
         FROM movies m LEFT JOIN latest l ON l.id = m.id LEFT JOIN users u ON u.id = l.user_id \
         WHERE m.missing = 0 ORDER BY m.size_bytes DESC, m.id",
    )
    .fetch_all(&s.db)
    .await?;
    let older = radarr_dates(s).await;
    Ok(rows
        .into_iter()
        .map(|r| {
            let since = r
                .tmdb_id
                .and_then(|t| older.get(&t))
                .filter(|d| d.as_str() < r.added_at.as_str())
                .cloned()
                .unwrap_or_else(|| r.added_at.clone());
            (r, since)
        })
        .collect())
}

/// Long enough here, and not watched for as long.
fn fits(r: &Row, since: &str, cutoff: &str) -> bool {
    since < cutoff && r.last_watched.as_deref().is_none_or(|w| w < cutoff)
}

fn suggestion(r: Row, since: String) -> Suggestion {
    Suggestion {
        id: r.id,
        title: r.title,
        year: r.year,
        poster_url: r.poster.map(|p| format!("/images/{p}")),
        size_bytes: r.size_bytes,
        added_at: r.added_at,
        here_since: since,
        last_watched: r.last_watched,
        last_by: r.last_by,
    }
}

async fn suggestions(State(s): State<AppState>, _: AdminUser, Query(q): Query<Months>) -> Result<Json<Suggestions>, ApiError> {
    let months = months(q.months);
    let cutoff = cutoff(&s, months).await?;
    let mut out = Suggestions {
        months,
        films: vec![],
        kept: vec![],
        on_lists: 0,
        tracking_since: sqlx::query_scalar("SELECT MIN(created_at) FROM users").fetch_one(&s.db).await?,
        first_from: None,
    };
    let mut first: Option<String> = None;
    for (r, since) in films(&s).await? {
        if r.kept {
            out.kept.push(suggestion(r, since));
        } else if !fits(&r, &since, &cutoff) {
            let from = r.last_watched.clone().filter(|w| *w > since).unwrap_or(since);
            if !r.on_list && first.as_ref().is_none_or(|f| from < *f) {
                first = Some(from);
            }
        } else if r.on_list {
            out.on_lists += 1;
        } else {
            out.films.push(suggestion(r, since));
        }
    }
    if let (true, Some(f)) = (out.films.is_empty(), first) {
        // One day more: "longer ago than", not "exactly".
        out.first_from = sqlx::query_scalar("SELECT date(?, ?, '+1 day')")
            .bind(f.get(..10).unwrap_or_default())
            .bind(format!("+{months} months"))
            .fetch_one(&s.db)
            .await?;
    }
    Ok(Json(out))
}

#[derive(Deserialize)]
struct Remove {
    id: i64,
    added_at: String,
    months: Option<i64>,
}

/// One film from the list. Checked again first: someone may have watched it
/// or put it on My list while the page was open.
async fn remove(State(s): State<AppState>, _: AdminUser, Json(b): Json<Remove>) -> Result<Json<crate::removal::Removed>, ApiError> {
    crate::removal::finish(async move { remove_now(&s, b).await }).await.map(Json)
}

async fn remove_now(s: &AppState, b: Remove) -> Result<crate::removal::Removed, ApiError> {
    let cutoff = cutoff(s, months(b.months)).await?;
    let ok = films(s)
        .await?
        .iter()
        .any(|(r, since)| r.id == b.id && r.added_at == b.added_at && !r.kept && !r.on_list && fits(r, since, &cutoff));
    if !ok {
        return Err(ApiError::BadRequest("this film is no longer suggested, so it was left alone".into()));
    }
    crate::removal::drop_movie(s, b.id).await
}

async fn keep(State(s): State<AppState>, _: AdminUser, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    sqlx::query("INSERT OR IGNORE INTO cleanup_keep (movie_id, kept_at) SELECT id, ? FROM movies WHERE id = ?")
        .bind(now())
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unkeep(State(s): State<AppState>, _: AdminUser, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM cleanup_keep WHERE movie_id = ?").bind(id).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// When Radarr got each film's file, by TMDB id. Kept for ten minutes; an
/// empty list when Radarr isn't there (then Palantíri's own dates count).
async fn radarr_dates(s: &AppState) -> HashMap<i64, String> {
    static CACHE: LazyLock<Mutex<Option<(Instant, HashMap<i64, String>)>>> = LazyLock::new(Default::default);
    let Some(radarr) = &s.radarr else { return HashMap::new() };
    let mut cache = CACHE.lock().await;
    if let Some((t, m)) = &*cache {
        if t.elapsed() < Duration::from_secs(600) {
            return m.clone();
        }
    }
    match radarr.file_dates().await {
        Ok(m) => {
            *cache = Some((Instant::now(), m.clone()));
            m
        }
        Err(e) => {
            tracing::warn!("Radarr's film dates: {e:#}");
            HashMap::new()
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn row(last: Option<&str>) -> Row {
        Row {
            id: 1,
            title: "Film".into(),
            year: None,
            poster: None,
            size_bytes: 1,
            added_at: String::new(),
            tmdb_id: None,
            last_watched: last.map(str::to_owned),
            last_by: None,
            kept: false,
            on_list: false,
        }
    }

    #[test]
    fn only_old_and_unwatched_films_fit() {
        let cut = "2026-06-24";
        assert!(fits(&row(None), "2025-01-01T00:00:00Z", cut));
        assert!(fits(&row(Some("2026-02-01")), "2025-01-01T00:00:00Z", cut));
        // Watched lately, or here only a short while.
        assert!(!fits(&row(Some("2026-12-01T20:00:00Z")), "2025-01-01T00:00:00Z", cut));
        assert!(!fits(&row(None), "2026-12-20T00:00:00Z", cut));
    }
}
