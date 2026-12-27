//! Shows and episodes for the apps.

use axum::extract::{Path, Query, Request, State};
use axum::http::StatusCode;
use axum::response::Response;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::auth::{CurrentUser, User};
use crate::error::ApiError;
use crate::{AppState, media, now, subtitles};

type ApiResult<T> = Result<Json<T>, ApiError>;

/// Shows ordered by their newest episode's air date (or when it was
/// added, if TMDB has no date), like Jellyfin with DateCreated = PremiereDate.
pub const NEWEST_EPISODE: &str = "(SELECT MAX(COALESCE(NULLIF(e.air_date, ''), e.added_at)) FROM episodes e \
     WHERE e.show_id = s.id AND e.missing = 0 AND e.id NOT IN (SELECT id FROM hidden_episodes)) DESC, s.id DESC";

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/shows", get(list_shows))
        .route("/api/shows/{id}", get(get_show))
        .route("/api/episodes/{id}", get(get_episode))
        .route("/api/episodes/{id}/stream", get(stream))
        .route("/api/episodes/{id}/convert", get(convert))
        .route("/api/episodes/{id}/subtitles", get(subs))
        .route("/api/episodes/{id}/audio", get(audio))
        .route("/api/episodes/{id}/video", get(video))
        .route("/api/episodes/{id}/subtitles/{index}", get(sub_file))
        .route("/api/episodes/{id}/picture-sub/{stream}", get(picture_sub))
        .route("/api/episodes/{id}/prepare", post(prepare))
        .route("/api/episodes/{id}/progress", put(save_progress))
        .route("/api/episodes/{id}/watched", post(set_watched))
        .route("/api/shows/{id}/watched", post(set_show_watched))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Show {
    pub id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub rating: Option<f64>,
    pub genres: Option<String>,
    #[serde(skip)]
    pub poster: Option<String>,
    #[serde(skip)]
    pub backdrop: Option<String>,
    #[sqlx(skip)]
    pub poster_url: Option<String>,
    #[sqlx(skip)]
    pub backdrop_url: Option<String>,
    pub added_at: String,
    pub episode_count: i64,
    pub watched_count: i64,
    pub season_count: i64,
    /// YouTube key of the trailer.
    pub trailer: Option<String>,
    pub certification: Option<String>,
    #[serde(skip)]
    pub logo: Option<String>,
    #[sqlx(skip)]
    pub logo_url: Option<String>,
    /// Its original and Swedish titles, where they differ, for searching.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other_titles: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Episode {
    pub id: i64,
    pub show_id: i64,
    pub show_title: String,
    pub season: i64,
    pub episode: i64,
    pub title: Option<String>,
    pub overview: Option<String>,
    #[serde(skip)]
    pub still: Option<String>,
    #[sqlx(skip)]
    pub still_url: Option<String>,
    #[serde(skip)]
    pub show_backdrop: Option<String>,
    #[sqlx(skip)]
    pub backdrop_url: Option<String>,
    pub runtime_min: Option<i64>,
    pub air_date: Option<String>,
    pub added_at: String,
    pub position_secs: Option<f64>,
    pub duration_secs: Option<f64>,
    pub watched: Option<bool>,
    /// Seconds into the episode; None when not (yet) found.
    pub intro_start: Option<f64>,
    pub intro_end: Option<f64>,
    pub credits_start: Option<f64>,
}

pub(crate) const SHOW_SELECT: &str = "SELECT s.id, s.title, s.year, s.overview, s.rating, s.genres, s.poster, s.backdrop, s.added_at, \
    s.trailer, s.certification, s.logo, s.other_titles, \
    (SELECT COUNT(*) FROM episodes e WHERE e.show_id = s.id AND e.missing = 0 AND e.id NOT IN (SELECT id FROM hidden_episodes)) AS episode_count, \
    (SELECT COUNT(*) FROM episodes e JOIN episode_progress p ON p.episode_id = e.id AND p.user_id = u.id \
       WHERE e.show_id = s.id AND e.missing = 0 AND e.id NOT IN (SELECT id FROM hidden_episodes) AND p.watched = 1) AS watched_count, \
    (SELECT COUNT(DISTINCT e.season) FROM episodes e WHERE e.show_id = s.id AND e.missing = 0 AND e.id NOT IN (SELECT id FROM hidden_episodes) AND e.season > 0) AS season_count \
    FROM shows s JOIN users u ON u.id = ? WHERE s.missing = 0 AND s.id NOT IN (SELECT id FROM hidden_shows) \
    AND (u.max_age IS NULL OR (s.age IS NOT NULL AND s.age <= u.max_age))";

pub const EPISODE_SELECT: &str = "SELECT e.id, e.show_id, s.title AS show_title, e.season, e.episode, e.title, e.overview, \
    e.still, s.backdrop AS show_backdrop, e.runtime_min, e.air_date, e.added_at, p.position_secs, p.duration_secs, p.watched, \
    m.intro_start, m.intro_end, m.credits_start \
    FROM episodes e JOIN shows s ON s.id = e.show_id JOIN users u ON u.id = ? \
    LEFT JOIN episode_progress p ON p.episode_id = e.id AND p.user_id = u.id \
    LEFT JOIN episode_markers m ON m.episode_id = e.id WHERE e.missing = 0 \
    AND e.id NOT IN (SELECT id FROM hidden_episodes) \
    AND (u.max_age IS NULL OR (s.age IS NOT NULL AND s.age <= u.max_age))";

pub(crate) fn show_urls(mut s: Show) -> Show {
    s.logo_url = s.logo.as_ref().map(|p| crate::sized::url(&p));
    s.poster_url = s.poster.as_ref().map(|p| crate::sized::url(&p));
    s.backdrop_url = s.backdrop.as_ref().map(|p| crate::sized::url(&p));
    s
}

pub fn episode_urls(mut e: Episode) -> Episode {
    e.still_url = e.still.as_ref().map(|p| crate::sized::url(&p));
    e.backdrop_url = e.show_backdrop.as_ref().map(|p| crate::sized::url(&p));
    e
}

#[derive(Deserialize)]
struct ShowQuery {
    sort: Option<String>,
}

async fn list_shows(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Query(q): Query<ShowQuery>,
) -> ApiResult<Vec<Show>> {
    let order = match q.sort.as_deref() {
        Some("added") => NEWEST_EPISODE,
        Some("year") => "s.year DESC",
        _ => "s.title COLLATE NOCASE",
    };
    let shows = sqlx::query_as::<_, Show>(&format!("{SHOW_SELECT} ORDER BY {order}"))
        .bind(user.id)
        .fetch_all(&s.db)
        .await?;
    Ok(Json(shows.into_iter().map(show_urls).collect()))
}

pub async fn shows_where(
    s: &AppState,
    user: &User,
    filter: &str,
    order: &str,
    limit: i64,
) -> Result<Vec<Show>, ApiError> {
    let shows = sqlx::query_as::<_, Show>(&format!(
        "{SHOW_SELECT} {filter} ORDER BY {order} LIMIT {limit}"
    ))
    .bind(user.id)
    .fetch_all(&s.db)
    .await?;
    Ok(shows.into_iter().map(show_urls).collect())
}

#[derive(Serialize)]
struct Season {
    season: i64,
    episodes: Vec<Episode>,
}

#[derive(Serialize)]
struct ShowPage {
    show: Show,
    seasons: Vec<Season>,
    next_up: Option<Episode>,
}

async fn get_show(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<ShowPage> {
    let show = sqlx::query_as::<_, Show>(&format!("{SHOW_SELECT} AND s.id = ?"))
        .bind(user.id)
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .map(show_urls)
        .ok_or(ApiError::NotFound)?;
    let eps = sqlx::query_as::<_, Episode>(&format!(
        "{EPISODE_SELECT} AND e.show_id = ? ORDER BY e.season, e.episode"
    ))
    .bind(user.id)
    .bind(id)
    .fetch_all(&s.db)
    .await?;
    let next_up = next_up_for(&s, &user, id).await?;
    let mut seasons: Vec<Season> = Vec::new();
    for e in eps.into_iter().map(episode_urls) {
        match seasons.last_mut() {
            Some(last) if last.season == e.season => last.episodes.push(e),
            _ => seasons.push(Season {
                season: e.season,
                episodes: vec![e],
            }),
        }
    }
    // Specials last.
    seasons.sort_by_key(|x| if x.season == 0 { i64::MAX } else { x.season });
    Ok(Json(ShowPage {
        show,
        seasons,
        next_up,
    }))
}

/// The episode to play next: one you are partway through, else the first
/// unwatched one after the last one you watched, else the first episode.
/// One left halfway no longer counts once a later one has been watched since.
/// Watching a show again: the one right after, though it was seen before.
pub async fn next_up_for(
    s: &AppState,
    user: &User,
    show_id: i64,
) -> Result<Option<Episode>, ApiError> {
    let started = sqlx::query_as::<_, Episode>(&format!(
        "{EPISODE_SELECT} AND e.show_id = ? AND p.position_secs > 0 AND NOT EXISTS ( \
           SELECT 1 FROM episode_progress q JOIN episodes x ON x.id = q.episode_id \
           WHERE q.user_id = u.id AND x.show_id = e.show_id AND q.watched = 1 \
           AND (x.season > e.season OR (x.season = e.season AND x.episode > e.episode)) \
           AND julianday(q.updated_at) > julianday(p.updated_at)) \
         ORDER BY p.updated_at DESC LIMIT 1"
    ))
    .bind(user.id)
    .bind(show_id)
    .fetch_optional(&s.db)
    .await?;
    if started.is_some() {
        return Ok(started.map(episode_urls));
    }
    let latest: Option<(i64, i64, bool)> = sqlx::query_as(
        "SELECT e.season, e.episode, p.again FROM episode_progress p JOIN episodes e ON e.id = p.episode_id \
         WHERE p.user_id = ? AND e.show_id = ? AND p.watched = 1 AND e.season > 0 \
         ORDER BY julianday(p.updated_at) DESC, e.season DESC, e.episode DESC LIMIT 1",
    )
    .bind(user.id)
    .bind(show_id)
    .fetch_optional(&s.db)
    .await?;
    if let Some((season, episode, true)) = latest {
        let after = sqlx::query_as::<_, Episode>(&format!(
            "{EPISODE_SELECT} AND e.show_id = ?2 AND (e.season > ?3 OR (e.season = ?3 AND e.episode > ?4)) \
             ORDER BY e.season, e.episode LIMIT 1"
        ))
        .bind(user.id)
        .bind(show_id)
        .bind(season)
        .bind(episode)
        .fetch_optional(&s.db)
        .await?;
        if after.is_some() {
            return Ok(after.map(episode_urls));
        }
    }
    let last: Option<(i64, i64)> = sqlx::query_as(
        "SELECT e.season, e.episode FROM episode_progress p JOIN episodes e ON e.id = p.episode_id \
         WHERE p.user_id = ? AND e.show_id = ? AND p.watched = 1 AND e.season > 0 ORDER BY e.season DESC, e.episode DESC LIMIT 1",
    )
    .bind(user.id)
    .bind(show_id)
    .fetch_optional(&s.db)
    .await?;
    let (ls, le) = last.unwrap_or((0, 0));
    let next = sqlx::query_as::<_, Episode>(&format!(
        "{EPISODE_SELECT} AND e.show_id = ? AND e.season > 0 AND COALESCE(p.watched, 0) = 0 \
         AND (e.season > ? OR (e.season = ? AND e.episode > ?)) ORDER BY e.season, e.episode LIMIT 1"
    ))
    .bind(user.id)
    .bind(show_id)
    .bind(ls)
    .bind(ls)
    .bind(le)
    .fetch_optional(&s.db)
    .await?;
    Ok(next.map(episode_urls))
}

async fn find(s: &AppState, user: &User, id: i64) -> Result<Episode, ApiError> {
    sqlx::query_as::<_, Episode>(&format!("{EPISODE_SELECT} AND e.id = ?"))
        .bind(user.id)
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .map(episode_urls)
        .ok_or(ApiError::NotFound)
}

#[derive(Serialize)]
struct EpisodePage {
    episode: Episode,
    /// What plays after this one (for "Next episode" and autoplay).
    next: Option<Episode>,
}

async fn get_episode(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<EpisodePage> {
    let episode = find(&s, &user, id).await?;
    let next = sqlx::query_as::<_, Episode>(&format!(
        "{EPISODE_SELECT} AND e.show_id = ? AND e.season > 0 AND (e.season > ? OR (e.season = ? AND e.episode > ?)) \
         ORDER BY e.season, e.episode LIMIT 1"
    ))
    .bind(user.id)
    .bind(episode.show_id)
    .bind(episode.season)
    .bind(episode.season)
    .bind(episode.episode)
    .fetch_optional(&s.db)
    .await?
    .map(episode_urls);
    Ok(Json(EpisodePage { episode, next }))
}

pub(crate) async fn path_of(s: &AppState, id: i64) -> Result<String, ApiError> {
    let (path,): (String,) =
        sqlx::query_as("SELECT path FROM episodes WHERE id = ? AND missing = 0")
            .bind(id)
            .fetch_optional(&s.db)
            .await?
            .ok_or(ApiError::NotFound)?;
    Ok(path)
}

async fn stream(
    State(s): State<AppState>,
    _: CurrentUser,
    Path(id): Path<i64>,
    req: Request,
) -> Result<Response, ApiError> {
    media::direct(path_of(&s, id).await?, req).await
}

async fn convert(
    State(s): State<AppState>,
    CurrentUser(who, _): CurrentUser,
    Path(id): Path<i64>,
    Query(q): Query<media::ConvertQuery>,
) -> Result<Response, ApiError> {
    media::convert(&s.config, path_of(&s, id).await?, q, &who).await
}

async fn audio(
    State(s): State<AppState>,
    _: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Vec<media::AudioStream>> {
    Ok(Json(media::audio_streams(&path_of(&s, id).await?).await?))
}

async fn subs(
    State(s): State<AppState>,
    _: CurrentUser,
    Path(id): Path<i64>,
    Query(q): Query<media::ListQuery>,
) -> ApiResult<Vec<subtitles::Subtitle>> {
    Ok(Json(media::subtitle_list_with(&path_of(&s, id).await?, q.pictures.unwrap_or(false)).await))
}

/// The next episode is coming up: wake its disk, read its streams and
/// list its subtitles now, so Next episode starts at once.
async fn prepare(State(s): State<AppState>, _: CurrentUser, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    let path = path_of(&s, id).await?;
    tokio::spawn(async move {
        use tokio::io::AsyncReadExt;
        if let Ok(mut f) = tokio::fs::File::open(&path).await {
            let mut buf = vec![0u8; 4 << 20];
            let _ = f.read(&mut buf).await;
        }
        let _ = media::probe_all(&path).await;
        let _ = media::subtitle_list(&path).await;
        media::read_ahead(&s.config, &path).await;
    });
    Ok(StatusCode::ACCEPTED)
}

async fn picture_sub(
    State(s): State<AppState>,
    _: CurrentUser,
    Path((id, stream)): Path<(i64, usize)>,
) -> Result<Response, ApiError> {
    media::picture_subtitle(&s.config, &path_of(&s, id).await?, stream).await
}

async fn sub_file(
    State(s): State<AppState>,
    _: CurrentUser,
    Path((id, index)): Path<(i64, usize)>,
    axum::extract::Query(q): axum::extract::Query<crate::media::SubQuery>,
) -> Result<Response, ApiError> {
    media::subtitle_file(&s.config, &path_of(&s, id).await?, index, q).await
}

#[derive(Deserialize)]
struct ProgressUpdate {
    position_secs: f64,
    duration_secs: Option<f64>,
    /// For something watched while the server couldn't be reached, as for films.
    ago_secs: Option<i64>,
}

async fn save_progress(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Path(id): Path<i64>,
    Json(p): Json<ProgressUpdate>,
) -> Result<StatusCode, ApiError> {
    find(&s, &user, id).await?;
    if p.ago_secs.is_none() {
        crate::media::mark_play();
        let secs = crate::api_admin::note_playing(&user, "episode", id, p.position_secs, p.duration_secs);
        crate::activity::add_watch(&s.db, user.id, "episode", id, secs).await;
    }
    // Episodes end with credits: past 92% counts as watched.
    let watched = p
        .duration_secs
        .is_some_and(|d| d > 0.0 && p.position_secs / d >= 0.92);
    sqlx::query(
        "INSERT INTO episode_progress (user_id, episode_id, position_secs, duration_secs, watched, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(user_id, episode_id) DO UPDATE SET \
         position_secs = excluded.position_secs, duration_secs = COALESCE(excluded.duration_secs, duration_secs), \
         again = CASE WHEN watched = 1 AND excluded.position_secs > 60 THEN 1 ELSE again END, \
         watched = MAX(watched, excluded.watched), updated_at = excluded.updated_at \
         WHERE ? OR julianday(updated_at) < julianday(excluded.updated_at)",
    )
    .bind(user.id)
    .bind(id)
    .bind(if watched { 0.0 } else { p.position_secs.max(0.0) })
    .bind(p.duration_secs)
    .bind(watched)
    .bind(p.ago_secs.map_or_else(now, crate::api::time_ago))
    .bind(p.ago_secs.is_none())
    .execute(&s.db)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct WatchedUpdate {
    watched: bool,
    /// As for [ProgressUpdate].
    ago_secs: Option<i64>,
}

async fn set_watched(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Path(id): Path<i64>,
    Json(w): Json<WatchedUpdate>,
) -> Result<StatusCode, ApiError> {
    find(&s, &user, id).await?;
    mark(&s, &user, &[id], w.watched, w.ago_secs).await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn set_show_watched(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Path(id): Path<i64>,
    Json(w): Json<WatchedUpdate>,
) -> Result<StatusCode, ApiError> {
    let ids: Vec<(i64,)> =
        sqlx::query_as("SELECT id FROM episodes WHERE show_id = ? AND missing = 0")
            .bind(id)
            .fetch_all(&s.db)
            .await?;
    mark(
        &s,
        &user,
        &ids.into_iter().map(|x| x.0).collect::<Vec<_>>(),
        w.watched,
        w.ago_secs,
    )
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn mark(s: &AppState, user: &User, ids: &[i64], watched: bool, ago_secs: Option<i64>) -> Result<(), ApiError> {
    let at = ago_secs.map_or_else(now, crate::api::time_ago);
    let mut tx = s.db.begin().await?;
    for id in ids {
        sqlx::query(
            "INSERT INTO episode_progress (user_id, episode_id, position_secs, watched, updated_at) VALUES (?, ?, 0, ?, ?) \
             ON CONFLICT(user_id, episode_id) DO UPDATE SET position_secs = 0, again = CASE WHEN excluded.watched = 1 THEN again ELSE 0 END, watched = excluded.watched, updated_at = excluded.updated_at \
             WHERE ? OR julianday(updated_at) < julianday(excluded.updated_at)",
        )
        .bind(user.id)
        .bind(id)
        .bind(watched)
        .bind(&at)
        .bind(ago_secs.is_none())
        .execute(&mut *tx)
        .await?;
    }
    tx.commit().await?;
    Ok(())
}

async fn video(
    State(s): State<AppState>,
    _: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<media::VideoInfo> {
    Ok(Json(media::video_info(&path_of(&s, id).await?).await))
}
