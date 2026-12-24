//! More for the film and show pages: the cast with photos, "More like
//! this" from your own library, and chapters (also marked on the player's
//! seek bar).

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use axum::extract::{Path, State};
use axum::routing::get;
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::api::{Movie, MOVIE_SELECT};
use crate::api_shows::{Show, SHOW_SELECT};
use crate::auth::{CurrentUser, User};
use crate::error::ApiError;
use crate::AppState;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/movies/{id}/more", get(movie_more))
        .route("/api/shows/{id}/more", get(show_more))
        .route("/api/movies/{id}/chapters", get(movie_chapters))
        .route("/api/episodes/{id}/chapters", get(episode_chapters))
}

#[derive(Serialize, Deserialize, Clone)]
pub struct Person {
    pub name: String,
    pub character: Option<String>,
    #[serde(skip_serializing, default)]
    pub photo: Option<String>,
    #[serde(default)]
    pub photo_url: Option<String>,
}

#[derive(Serialize, Clone)]
pub struct Chapter {
    pub start: f64,
    pub title: Option<String>,
}

#[derive(Serialize)]
struct MovieMore {
    cast: Vec<Person>,
    similar: Vec<Movie>,
    chapters: Vec<Chapter>,
}

#[derive(Serialize)]
struct ShowMore {
    cast: Vec<Person>,
    similar: Vec<Show>,
}

pub fn cast_of(json: Option<&str>) -> Vec<Person> {
    let mut v: Vec<Person> = json.and_then(|j| serde_json::from_str(j).ok()).unwrap_or_default();
    for p in &mut v {
        p.photo_url = p.photo.as_ref().map(|f| format!("/images/{f}"));
    }
    v
}

fn genres(g: &Option<String>) -> Vec<String> {
    g.as_deref()
        .unwrap_or("")
        .split(',')
        .map(|x| x.trim().to_lowercase())
        .filter(|x| !x.is_empty())
        .collect()
}

/// Shared genres first (more is better), then the better rated, then the
/// newer. Only things this person may see.
fn score(mine: &[String], g: &Option<String>, rating: Option<f64>, year: Option<i64>) -> Option<(i64, i64, i64)> {
    let theirs = genres(g);
    let shared = theirs.iter().filter(|x| mine.contains(x)).count() as i64;
    if shared == 0 {
        return None;
    }
    // Same share of genres counts more when the other has few extra ones.
    let fit = shared * 100 / (theirs.len().max(mine.len()) as i64).max(1);
    Some((fit, (rating.unwrap_or(0.0) * 10.0) as i64, year.unwrap_or(0)))
}

/// Moves a match up (or down) by the person's thumbs for its genres.
fn liked(k: (i64, i64, i64), taste: &std::collections::HashMap<String, i64>, g: &Option<String>) -> (i64, i64, i64) {
    let t: i64 = genres(g).iter().map(|x| taste.get(x).copied().unwrap_or(0).clamp(-3, 3)).sum();
    (k.0 + t * 8, k.1, k.2)
}

async fn movie_more(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Path(id): Path<i64>,
) -> Result<Json<MovieMore>, ApiError> {
    let row: Option<(Option<String>, Option<String>, String, Option<i64>)> =
        sqlx::query_as("SELECT cast_json, genres, path, collection_id FROM movies WHERE id = ? AND missing = 0")
            .bind(id)
            .fetch_optional(&s.db)
            .await?;
    let (cast, g, path, collection) = row.ok_or(ApiError::NotFound)?;
    // The film's page is open: Play is likely next.
    crate::keyframes::warm(&s, "movies", vec![id]);
    let mine = genres(&g);
    let all = sqlx::query_as::<_, Movie>(&format!("{MOVIE_SELECT} AND m.id != ?"))
        .bind(user.id)
        .bind(id)
        .fetch_all(&s.db)
        .await?;
    // Thumbs: genres this person liked count more, thumbed-down films go.
    let taste = crate::mine::genre_taste(&s, user.id).await;
    let down = crate::mine::disliked(&s, user.id, "movie").await;
    let mut scored: Vec<((i64, i64, i64), Movie)> = all
        .into_iter()
        // The rest of a series has its own row on the page.
        .filter(|m| collection.is_none() || m.collection_id != collection)
        .filter(|m| !down.contains(&m.id))
        .filter_map(|m| score(&mine, &m.genres, m.rating, m.year).map(|k| (liked(k, &taste, &m.genres), m)))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    let similar = scored.into_iter().take(16).map(|x| crate::api::finish(x.1)).collect();
    Ok(Json(MovieMore {
        cast: cast_of(cast.as_deref()),
        similar,
        chapters: chapters(&path).await,
    }))
}

async fn show_more(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Path(id): Path<i64>,
) -> Result<Json<ShowMore>, ApiError> {
    let row: Option<(Option<String>, Option<String>)> =
        sqlx::query_as("SELECT cast_json, genres FROM shows WHERE id = ? AND missing = 0")
            .bind(id)
            .fetch_optional(&s.db)
            .await?;
    let (cast, g) = row.ok_or(ApiError::NotFound)?;
    let mine = genres(&g);
    let all = sqlx::query_as::<_, Show>(&format!("{SHOW_SELECT} AND s.id != ?"))
        .bind(user.id)
        .bind(id)
        .fetch_all(&s.db)
        .await?;
    let taste = crate::mine::genre_taste(&s, user.id).await;
    let down = crate::mine::disliked(&s, user.id, "show").await;
    let mut scored: Vec<((i64, i64, i64), Show)> = all
        .into_iter()
        .filter(|x| !down.contains(&x.id))
        .filter_map(|x| score(&mine, &x.genres, x.rating, x.year).map(|k| (liked(k, &taste, &x.genres), x)))
        .collect();
    scored.sort_by(|a, b| b.0.cmp(&a.0));
    Ok(Json(ShowMore {
        cast: cast_of(cast.as_deref()),
        similar: scored.into_iter().take(16).map(|x| crate::api_shows::show_urls(x.1)).collect(),
    }))
}

async fn movie_chapters(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Path(id): Path<i64>,
) -> Result<Json<Vec<Chapter>>, ApiError> {
    find_movie_ok(&s, &user, id).await?;
    Ok(Json(chapters(&path_for(&s, "movies", id).await?).await))
}

async fn episode_chapters(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Path(id): Path<i64>,
) -> Result<Json<Vec<Chapter>>, ApiError> {
    let _ = &user;
    Ok(Json(chapters(&path_for(&s, "episodes", id).await?).await))
}

/// Kids profiles may not peek at films above their age.
async fn find_movie_ok(s: &AppState, user: &User, id: i64) -> Result<(), ApiError> {
    sqlx::query_scalar::<_, i64>(&format!("SELECT m.id FROM ({MOVIE_SELECT} AND m.id = ?) m"))
        .bind(user.id)
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .map(|_| ())
        .ok_or(ApiError::NotFound)
}

async fn path_for(s: &AppState, table: &str, id: i64) -> Result<String, ApiError> {
    let sql = format!("SELECT path FROM {table} WHERE id = ? AND missing = 0");
    sqlx::query_scalar::<_, String>(&sql)
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)
}

/// The file's chapters (ffprobe), remembered while the file stays the same.
/// Files without real chapters (none, or only one) give an empty list.
pub async fn chapters(path: &str) -> Vec<Chapter> {
    static CACHE: LazyLock<Mutex<HashMap<String, (u64, Vec<Chapter>)>>> = LazyLock::new(Default::default);
    let size = tokio::fs::metadata(path).await.map(|m| m.len()).unwrap_or(0);
    if let Some((sz, c)) = CACHE.lock().unwrap().get(path) {
        if *sz == size {
            return c.clone();
        }
    }
    let mut list = Vec::new();
    if let Some(v) = crate::media::probe_all(path).await {
        for c in v["chapters"].as_array().into_iter().flatten() {
            let start = c["start_time"].as_str().and_then(|x| x.parse::<f64>().ok()).unwrap_or(0.0);
            let title = c["tags"]["title"].as_str().map(str::to_string).filter(|t| !t.trim().is_empty());
            list.push(Chapter { start, title });
        }
    }
    if list.len() < 2 {
        list.clear();
    }
    let mut cache = CACHE.lock().unwrap();
    if cache.len() > 500 {
        cache.clear();
    }
    cache.insert(path.to_string(), (size, list.clone()));
    list
}

#[cfg(test)]
mod tests {
    #[test]
    fn similar_scores() {
        let mine = super::genres(&Some("Fantasy, Adventure".into()));
        assert!(super::score(&mine, &Some("Drama".into()), Some(8.0), None).is_none());
        let a = super::score(&mine, &Some("Adventure, Fantasy".into()), Some(7.0), None).unwrap();
        let b = super::score(&mine, &Some("Adventure, Comedy, Family".into()), Some(9.0), None).unwrap();
        assert!(a > b);
    }
}
