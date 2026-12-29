//! Things each person keeps for themselves: My list, followed shows (and
//! their new episodes), thumbs up/down, a profile picture, a PIN for
//! switching to them on shared devices, and their year in Lunarwave.

use std::collections::HashMap;

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use sqlx::SqlitePool;

use crate::auth::{self, CurrentUser};
use crate::error::ApiError;
use crate::{AppState, now};

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/mylist", get(my_list))
        .route("/api/mylist/{kind}/{id}", put(list_add).delete(list_remove))
        .route("/api/follows", get(follows))
        .route("/api/follows/{id}", put(follow).delete(unfollow))
        .route("/api/episodes/new", get(new_episodes))
        .route("/api/ratings", get(ratings))
        .route("/api/ratings/{kind}/{id}", put(rate))
        .route("/api/avatars", get(avatars))
        .route("/api/me/avatar", put(set_avatar))
        .route("/api/me/home", get(home_rows).put(set_home_rows))
        .route("/api/me/pin", get(pin_state).put(set_pin))
        .route("/api/me/pin/check", post(check_pin))
        .route("/api/me/lock", post(lock))
        .route("/api/me/year", get(year))
}

fn kind_ok(kind: &str) -> Result<(), ApiError> {
    if matches!(kind, "movie" | "show") { Ok(()) } else { Err(ApiError::BadRequest("kind is movie or show".into())) }
}

// ---------- My list ----------

#[derive(Serialize, sqlx::FromRow)]
struct Saved {
    kind: String,
    id: i64,
    added_at: String,
}

async fn my_list(State(s): State<AppState>, CurrentUser(u, _): CurrentUser) -> Result<Json<Vec<Saved>>, ApiError> {
    let rows = sqlx::query_as::<_, Saved>(
        "SELECT kind, item_id AS id, added_at FROM my_list WHERE user_id = ? ORDER BY added_at DESC",
    )
    .bind(u.id)
    .fetch_all(&s.db)
    .await?;
    Ok(Json(rows))
}

async fn list_add(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path((kind, id)): Path<(String, i64)>) -> Result<StatusCode, ApiError> {
    kind_ok(&kind)?;
    sqlx::query("INSERT OR IGNORE INTO my_list (user_id, kind, item_id, added_at) VALUES (?, ?, ?, ?)")
        .bind(u.id)
        .bind(&kind)
        .bind(id)
        .bind(now())
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn list_remove(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path((kind, id)): Path<(String, i64)>) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM my_list WHERE user_id = ? AND kind = ? AND item_id = ?")
        .bind(u.id)
        .bind(&kind)
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- followed shows ----------

async fn follows(State(s): State<AppState>, CurrentUser(u, _): CurrentUser) -> Result<Json<Vec<i64>>, ApiError> {
    let rows: Vec<(i64,)> = sqlx::query_as("SELECT show_id FROM follows WHERE user_id = ?").bind(u.id).fetch_all(&s.db).await?;
    Ok(Json(rows.into_iter().map(|r| r.0).collect()))
}

async fn follow(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    sqlx::query("INSERT OR IGNORE INTO follows (user_id, show_id, since) VALUES (?, ?, ?)")
        .bind(u.id)
        .bind(id)
        .bind(now())
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn unfollow(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path(id): Path<i64>) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM follows WHERE user_id = ? AND show_id = ?").bind(u.id).bind(id).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct After {
    after: Option<i64>,
}

#[derive(Serialize, sqlx::FromRow)]
struct NewEpisode {
    id: i64,
    show_id: i64,
    show_title: String,
    season: i64,
    episode: i64,
    title: Option<String>,
}

#[derive(Serialize)]
struct NewEpisodes {
    /// Pass back as `after` next time.
    last: i64,
    items: Vec<NewEpisode>,
}

/// Episodes of followed shows added since `after` (an episode id). Without
/// `after`, only where things stand now (nothing old is announced). A second
/// file of an episode that was already here (a better copy) isn't news.
async fn new_episodes(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Query(q): Query<After>) -> Result<Json<NewEpisodes>, ApiError> {
    // Not past one that isn't shown yet: it is news once it is.
    let (last,): (i64,) = sqlx::query_as("SELECT COALESCE((SELECT MIN(id) - 1 FROM hidden_episodes), MAX(id), 0) FROM episodes").fetch_one(&s.db).await?;
    let Some(after) = q.after else {
        return Ok(Json(NewEpisodes { last, items: vec![] }));
    };
    // Never back: what was told once isn't told again.
    let last = last.max(after);
    let items = sqlx::query_as::<_, NewEpisode>(
        "SELECT e.id, e.show_id, s.title AS show_title, e.season, e.episode, e.title FROM episodes e \
         JOIN shows s ON s.id = e.show_id JOIN follows f ON f.show_id = e.show_id AND f.user_id = ? \
         WHERE e.id > ? AND e.id <= ? AND e.missing = 0 AND e.season > 0 AND e.added_at >= f.since \
         AND NOT EXISTS (SELECT 1 FROM episodes o WHERE o.show_id = e.show_id AND o.season = e.season \
           AND o.episode = e.episode AND o.id < e.id) ORDER BY e.id LIMIT 300",
    )
    .bind(u.id)
    .bind(after)
    .bind(last)
    .fetch_all(&s.db)
    .await?;
    Ok(Json(NewEpisodes { last, items }))
}

// ---------- thumbs ----------

#[derive(Serialize, sqlx::FromRow)]
struct Rating {
    kind: String,
    id: i64,
    value: i64,
}

async fn ratings(State(s): State<AppState>, CurrentUser(u, _): CurrentUser) -> Result<Json<Vec<Rating>>, ApiError> {
    let rows = sqlx::query_as::<_, Rating>("SELECT kind, item_id AS id, value FROM ratings WHERE user_id = ?")
        .bind(u.id)
        .fetch_all(&s.db)
        .await?;
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct Rate {
    /// 1 up, -1 down, 0 takes it away.
    value: i64,
}

async fn rate(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Path((kind, id)): Path<(String, i64)>, Json(r): Json<Rate>) -> Result<StatusCode, ApiError> {
    kind_ok(&kind)?;
    if r.value == 0 {
        sqlx::query("DELETE FROM ratings WHERE user_id = ? AND kind = ? AND item_id = ?")
            .bind(u.id)
            .bind(&kind)
            .bind(id)
            .execute(&s.db)
            .await?;
    } else {
        sqlx::query(
            "INSERT INTO ratings (user_id, kind, item_id, value, at) VALUES (?, ?, ?, ?, ?) \
             ON CONFLICT(user_id, kind, item_id) DO UPDATE SET value = excluded.value, at = excluded.at",
        )
        .bind(u.id)
        .bind(&kind)
        .bind(id)
        .bind(r.value.signum())
        .bind(now())
        .execute(&s.db)
        .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

/// Genres this person liked (+) and disliked (−), for "More like this".
pub async fn genre_taste(s: &AppState, user_id: i64) -> HashMap<String, i64> {
    let rows: Vec<(Option<String>, i64)> = sqlx::query_as(
        "SELECT m.genres, r.value FROM ratings r JOIN movies m ON r.kind = 'movie' AND m.id = r.item_id WHERE r.user_id = ? \
         UNION ALL SELECT sh.genres, r.value FROM ratings r JOIN shows sh ON r.kind = 'show' AND sh.id = r.item_id WHERE r.user_id = ?",
    )
    .bind(user_id)
    .bind(user_id)
    .fetch_all(&s.db)
    .await
    .unwrap_or_default();
    let mut out = HashMap::new();
    for (g, v) in rows {
        for x in g.unwrap_or_default().split(',').map(|x| x.trim().to_string()).filter(|x| !x.is_empty()) {
            *out.entry(x).or_insert(0) += v;
        }
    }
    out
}

/// What this person thumbed down (left out of "More like this").
pub async fn disliked(s: &AppState, user_id: i64, kind: &str) -> Vec<i64> {
    sqlx::query_as::<_, (i64,)>("SELECT item_id FROM ratings WHERE user_id = ? AND kind = ? AND value < 0")
        .bind(user_id)
        .bind(kind)
        .fetch_all(&s.db)
        .await
        .unwrap_or_default()
        .into_iter()
        .map(|r| r.0)
        .collect()
}

// ---------- profile picture ----------

/// Everyone's picture: {user id: picture name}. Who's watching shows them.
async fn avatars(State(s): State<AppState>, _: CurrentUser) -> Result<Json<HashMap<i64, String>>, ApiError> {
    let rows: Vec<(i64, String)> = sqlx::query_as("SELECT id, avatar FROM users WHERE avatar IS NOT NULL").fetch_all(&s.db).await?;
    Ok(Json(rows.into_iter().collect()))
}

#[derive(Deserialize)]
struct Avatar {
    avatar: Option<String>,
}

async fn set_avatar(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Json(a): Json<Avatar>) -> Result<StatusCode, ApiError> {
    let v = a.avatar.filter(|x| !x.is_empty() && x.len() <= 40 && x.chars().all(|c| c.is_ascii_alphanumeric() || c == '-'));
    sqlx::query("UPDATE users SET avatar = ? WHERE id = ?").bind(v).bind(u.id).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- the rows on Home ----------

/// The rows in the order this person wants them, and the ones turned off.
/// Rows the lists don't name (new ones) come where the app puts them.
#[derive(Serialize, Deserialize, Default)]
struct HomeRows {
    #[serde(default)]
    order: Vec<String>,
    #[serde(default)]
    hidden: Vec<String>,
}

async fn home_rows(State(s): State<AppState>, CurrentUser(u, _): CurrentUser) -> Result<Json<HomeRows>, ApiError> {
    let (rows,): (Option<String>,) = sqlx::query_as("SELECT home_rows FROM users WHERE id = ?").bind(u.id).fetch_one(&s.db).await?;
    Ok(Json(rows.and_then(|r| serde_json::from_str(&r).ok()).unwrap_or_default()))
}

async fn set_home_rows(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Json(r): Json<HomeRows>) -> Result<StatusCode, ApiError> {
    let fine = |l: &[String]| l.len() <= 40 && l.iter().all(|x| !x.is_empty() && x.len() <= 24 && x.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit()));
    if !fine(&r.order) || !fine(&r.hidden) {
        return Err(ApiError::BadRequest("not rows of the Home page".into()));
    }
    let v = (!r.order.is_empty() || !r.hidden.is_empty()).then(|| serde_json::to_string(&r).unwrap_or_default());
    sqlx::query("UPDATE users SET home_rows = ? WHERE id = ?").bind(v).bind(u.id).execute(&s.db).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- PIN ----------

#[derive(Serialize)]
struct PinState {
    set: bool,
}

async fn pin_state(State(s): State<AppState>, CurrentUser(u, _): CurrentUser) -> Result<Json<PinState>, ApiError> {
    let (h,): (Option<String>,) = sqlx::query_as("SELECT pin_hash FROM users WHERE id = ?").bind(u.id).fetch_one(&s.db).await?;
    Ok(Json(PinState { set: h.is_some() }))
}

#[derive(Deserialize)]
struct Pin {
    /// Four digits, or null to take the PIN away.
    pin: Option<String>,
    /// The PIN there is now, or the account's password.
    current: Option<String>,
}

/// Does this sign-in wait for its person's PIN?
pub(crate) async fn is_locked(db: &SqlitePool, kept: &str) -> Result<bool, sqlx::Error> {
    Ok(sqlx::query_scalar::<_, bool>("SELECT x.locked AND u.pin_hash IS NOT NULL FROM sessions x JOIN users u ON u.id = x.user_id WHERE x.token = ?")
        .bind(kept)
        .fetch_optional(db)
        .await?
        .unwrap_or(false))
}

/// From now on this sign-in needs its person's PIN (if they have one).
pub(crate) async fn lock_session(db: &SqlitePool, kept: &str) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE sessions SET locked = 1 WHERE token = ? AND user_id IN (SELECT id FROM users WHERE pin_hash IS NOT NULL)")
        .bind(kept)
        .execute(db)
        .await?;
    Ok(())
}

/// The app says someone else takes over this device.
async fn lock(State(s): State<AppState>, CurrentUser(_, token): CurrentUser) -> Result<StatusCode, ApiError> {
    lock_session(&s.db, &token).await?;
    Ok(StatusCode::NO_CONTENT)
}

/// Changing a PIN, or taking it away, needs the one there is (or the
/// password, for a forgotten PIN).
async fn set_pin(State(s): State<AppState>, CurrentUser(u, token): CurrentUser, Json(p): Json<Pin>) -> Result<StatusCode, ApiError> {
    let (old,): (Option<String>,) = sqlx::query_as("SELECT pin_hash FROM users WHERE id = ?").bind(u.id).fetch_one(&s.db).await?;
    if let Some(old) = old {
        let now = p.current.as_deref().map(str::trim).filter(|c| !c.is_empty()).ok_or_else(|| {
            ApiError::BadRequest("type your current PIN too (update the app if it doesn't ask for it)".into())
        })?;
        let four = now.len() == 4 && now.bytes().all(|c| c.is_ascii_digit());
        if !(four && crate::safety::right_pin(&s, &u, now, &old).await?) {
            crate::safety::own_password(&s, &u, now)
                .await
                .map_err(|e| match e {
                    ApiError::BadRequest(_) => ApiError::BadRequest("your current PIN is wrong".into()),
                    e => e,
                })?;
        }
    }
    let hash = match p.pin {
        None => None,
        Some(pin) => {
            if pin.len() != 4 || !pin.chars().all(|c| c.is_ascii_digit()) {
                return Err(ApiError::BadRequest("the PIN is four digits".into()));
            }
            Some(tokio::task::spawn_blocking(move || auth::hash_password(&pin)).await.map_err(|e| anyhow::anyhow!("{e}"))??)
        }
    };
    sqlx::query("UPDATE users SET pin_hash = ? WHERE id = ?").bind(hash).bind(u.id).execute(&s.db).await?;
    unlock(&s.db, &token).await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct PinTry {
    pin: String,
}

async fn unlock(db: &SqlitePool, kept: &str) -> Result<(), sqlx::Error> {
    sqlx::query("UPDATE sessions SET locked = 0 WHERE token = ?").bind(kept).execute(db).await?;
    Ok(())
}

/// The right PIN unlocks this sign-in.
async fn check_pin(State(s): State<AppState>, CurrentUser(u, token): CurrentUser, Json(p): Json<PinTry>) -> Result<StatusCode, ApiError> {
    let (h,): (Option<String>,) = sqlx::query_as("SELECT pin_hash FROM users WHERE id = ?").bind(u.id).fetch_one(&s.db).await?;
    if let Some(h) = h {
        if !crate::safety::right_pin(&s, &u, &p.pin, &h).await? {
            return Err(ApiError::BadRequest("that PIN isn't right".into()));
        }
    }
    unlock(&s.db, &token).await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- the year in Lunarwave ----------

#[derive(Deserialize)]
struct YearQ {
    year: Option<i32>,
}

#[derive(Serialize)]
struct Top {
    kind: String,
    id: i64,
    title: String,
    poster_url: Option<String>,
    hours: f64,
}

#[derive(Serialize)]
struct Actor {
    name: String,
    photo_url: Option<String>,
    films: i64,
}

#[derive(Serialize)]
struct Year {
    year: i32,
    hours: f64,
    films: i64,
    episodes: i64,
    days: i64,
    /// "2026-03" style, the month with most hours.
    busiest_month: Option<String>,
    longest_day: Option<String>,
    longest_day_hours: f64,
    top_films: Vec<Top>,
    top_shows: Vec<Top>,
    top_genre: Option<String>,
    actor: Option<Actor>,
}

async fn year(State(s): State<AppState>, CurrentUser(u, _): CurrentUser, Query(q): Query<YearQ>) -> Result<Json<Year>, ApiError> {
    let y = q.year.unwrap_or_else(|| now()[..4].parse().unwrap_or(2026));
    let from = format!("{y}-01-01");
    let to = format!("{}-01-01", y + 1);
    let rows: Vec<(String, String, i64, f64)> = sqlx::query_as(
        "SELECT day, kind, item_id, secs FROM watch_time WHERE user_id = ? AND day >= ? AND day < ?",
    )
    .bind(u.id)
    .bind(&from)
    .bind(&to)
    .fetch_all(&s.db)
    .await?;
    let mut total = 0.0;
    let mut per_day: HashMap<String, f64> = HashMap::new();
    let mut per_month: HashMap<String, f64> = HashMap::new();
    let mut per_film: HashMap<i64, f64> = HashMap::new();
    let mut per_episode: HashMap<i64, f64> = HashMap::new();
    for (day, kind, id, secs) in &rows {
        total += secs;
        *per_day.entry(day.clone()).or_default() += secs;
        *per_month.entry(day.chars().take(7).collect()).or_default() += secs;
        match kind.as_str() {
            "movie" => *per_film.entry(*id).or_default() += secs,
            "episode" => *per_episode.entry(*id).or_default() += secs,
            _ => {}
        }
    }
    // A film or episode counts once a few minutes were watched.
    let films: Vec<(i64, f64)> = per_film.iter().filter(|x| *x.1 >= 600.0).map(|(a, b)| (*a, *b)).collect();
    let episodes = per_episode.values().filter(|x| **x >= 300.0).count() as i64;
    let longest = per_day.iter().max_by(|a, b| a.1.total_cmp(b.1)).map(|(d, h)| (d.clone(), *h));
    let busiest = per_month.iter().max_by(|a, b| a.1.total_cmp(b.1)).map(|(m, _)| m.clone());

    let mut top_films = Vec::new();
    let mut by_hours = films.clone();
    by_hours.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut genres: HashMap<String, f64> = HashMap::new();
    let mut actors: HashMap<String, (i64, Option<String>)> = HashMap::new();
    for (id, secs) in &by_hours {
        let row: Option<(String, Option<String>, Option<String>, Option<String>)> =
            sqlx::query_as("SELECT title, poster, genres, cast_json FROM movies WHERE id = ?").bind(id).fetch_optional(&s.db).await?;
        let Some((title, poster, g, cast)) = row else { continue };
        for x in g.unwrap_or_default().split(',').map(str::trim).filter(|x| !x.is_empty()) {
            *genres.entry(x.to_string()).or_default() += secs;
        }
        // The first billed few: the people the film is really about.
        let people: Vec<crate::details::Person> = cast.as_deref().and_then(|c| serde_json::from_str(c).ok()).unwrap_or_default();
        for p in people.into_iter().take(5) {
            let e = actors.entry(p.name).or_insert((0, None));
            e.0 += 1;
            if e.1.is_none() {
                e.1 = p.photo.map(|x| crate::sized::url(&x));
            }
        }
        if top_films.len() < 5 {
            top_films.push(Top { kind: "movie".into(), id: *id, title, poster_url: poster.map(|p| crate::sized::url(&p)), hours: secs / 3600.0 });
        }
    }
    // Shows: all their episodes together.
    let mut per_show: HashMap<i64, f64> = HashMap::new();
    for (ep, secs) in &per_episode {
        let sid: Option<(i64,)> = sqlx::query_as("SELECT show_id FROM episodes WHERE id = ?").bind(ep).fetch_optional(&s.db).await?;
        if let Some((sid,)) = sid {
            *per_show.entry(sid).or_default() += secs;
        }
    }
    let mut shows: Vec<(i64, f64)> = per_show.into_iter().collect();
    shows.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut top_shows = Vec::new();
    for (id, secs) in shows.into_iter().take(5) {
        let row: Option<(String, Option<String>, Option<String>)> =
            sqlx::query_as("SELECT title, poster, genres FROM shows WHERE id = ?").bind(id).fetch_optional(&s.db).await?;
        if let Some((title, poster, g)) = row {
            for x in g.unwrap_or_default().split(',').map(str::trim).filter(|x| !x.is_empty()) {
                *genres.entry(x.to_string()).or_default() += secs;
            }
            top_shows.push(Top { kind: "show".into(), id, title, poster_url: poster.map(|p| crate::sized::url(&p)), hours: secs / 3600.0 });
        }
    }
    let actor = actors
        .into_iter()
        .filter(|a| a.1.0 >= 2)
        .max_by_key(|a| a.1.0)
        .map(|(name, (films, photo_url))| Actor { name, photo_url, films });
    Ok(Json(Year {
        year: y,
        hours: total / 3600.0,
        films: films.len() as i64,
        episodes,
        days: per_day.values().filter(|x| **x >= 300.0).count() as i64,
        busiest_month: busiest,
        longest_day_hours: longest.as_ref().map(|x| x.1 / 3600.0).unwrap_or(0.0),
        longest_day: longest.map(|x| x.0),
        top_films,
        top_shows,
        top_genre: genres.into_iter().max_by(|a, b| a.1.total_cmp(&b.1)).map(|x| x.0),
        actor,
    }))
}
