//! Search, discover and requests: what Seerr did. A request goes on to
//! Radarr (films) or Sonarr (shows); when the film or show turns up in
//! the library, the person who asked sees "your request is here".

use axum::extract::{Path, Query, State};
use axum::http::{StatusCode, header};
use axum::response::{IntoResponse, Response};
use axum::routing::{delete, get, post};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};

use crate::auth::{AdminUser, CurrentUser};
use crate::error::ApiError;
use crate::tmdb::Found;
use crate::{AppState, now};

type ApiResult<T> = Result<Json<T>, ApiError>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/discover", get(discover))
        .route("/api/discover/row", get(discover_row))
        .route("/api/search", get(search))
        .route("/api/requests", get(list).post(create))
        .route("/api/requests/arrived", get(arrived))
        .route("/api/requests/services", get(services))
        .route("/api/requests/seasons", get(show_seasons))
        .route("/api/requests/{id}", delete(remove))
        .route("/api/requests/{id}/retry", post(retry))
        .route("/api/requests/{id}/seen", post(seen))
        .route("/api/tmdb/image/{seal}/{size}/{file}", get(image))
}

fn image_url(path: &Option<String>, size: &str) -> Option<String> {
    path.as_deref()
        .map(|p| {
            let name = format!("{size}/{}", p.trim_start_matches('/'));
            format!("/api/tmdb/image/{}/{name}", crate::sized::seal(&name))
        })
}

#[derive(Serialize)]
pub struct Item {
    pub kind: &'static str,
    pub tmdb_id: i64,
    pub title: String,
    pub year: Option<i32>,
    pub overview: Option<String>,
    pub rating: Option<f64>,
    pub poster_url: Option<String>,
    pub backdrop_url: Option<String>,
    /// Set when it is already in the library: the film or show id.
    pub library_id: Option<i64>,
    /// Set when someone has asked for it.
    pub request_id: Option<i64>,
    pub request_status: Option<String>,
}

async fn library_id(s: &AppState, kind: &str, tmdb_id: i64) -> Result<Option<i64>, sqlx::Error> {
    let sql = if kind == "movie" {
        "SELECT id FROM movies WHERE tmdb_id = ? AND missing = 0 AND id NOT IN (SELECT id FROM hidden_movies) LIMIT 1"
    } else {
        "SELECT id FROM shows WHERE tmdb_id = ? AND missing = 0 AND id NOT IN (SELECT id FROM hidden_shows) LIMIT 1"
    };
    Ok(sqlx::query_as::<_, (i64,)>(sql)
        .bind(tmdb_id)
        .fetch_optional(&s.db)
        .await?
        .map(|r| r.0))
}

/// Is it here, but still having its sound and subtitles checked?
async fn getting_ready(s: &AppState, kind: &str, tmdb_id: i64) -> Result<bool, sqlx::Error> {
    sqlx::query_scalar(if kind == "movie" {
        "SELECT EXISTS (SELECT 1 FROM movies WHERE tmdb_id = ? AND missing = 0 AND id IN (SELECT id FROM hidden_movies))"
    } else {
        "SELECT EXISTS (SELECT 1 FROM shows WHERE tmdb_id = ? AND missing = 0 AND id IN (SELECT id FROM hidden_shows))"
    })
    .bind(tmdb_id)
    .fetch_one(&s.db)
    .await
}

async fn annotate(s: &AppState, found: Vec<Found>) -> Result<Vec<Item>, sqlx::Error> {
    let mut out = Vec::with_capacity(found.len());
    for f in found {
        let library_id = library_id(s, f.kind, f.tmdb_id).await?;
        let req: Option<(i64, String)> =
            sqlx::query_as("SELECT id, status FROM requests WHERE kind = ? AND tmdb_id = ?")
                .bind(f.kind)
                .bind(f.tmdb_id)
                .fetch_optional(&s.db)
                .await?;
        out.push(Item {
            kind: f.kind,
            tmdb_id: f.tmdb_id,
            poster_url: image_url(&f.poster_path, "w780"),
            backdrop_url: image_url(&f.backdrop_path, "w1280"),
            title: f.title,
            year: f.year,
            overview: f.overview,
            rating: f.rating,
            library_id,
            request_id: req.as_ref().map(|r| r.0),
            request_status: match req {
                Some((_, st)) if st == "sent" && library_id.is_none() && getting_ready(s, f.kind, f.tmdb_id).await? => Some("preparing".into()),
                r => r.map(|r| r.1),
            },
        });
    }
    Ok(out)
}

fn tmdb(s: &AppState) -> Result<&crate::tmdb::Tmdb, ApiError> {
    s.tmdb
        .as_ref()
        .ok_or_else(|| ApiError::BadRequest("search needs a TMDB key on the server".into()))
}

#[derive(Serialize)]
struct Discover {
    trending: Vec<Item>,
    popular_movies: Vec<Item>,
    popular_shows: Vec<Item>,
    upcoming: Vec<Item>,
    can_request_movies: bool,
    can_request_shows: bool,
}

async fn discover(State(s): State<AppState>, CurrentUser(me, _): CurrentUser) -> ApiResult<Discover> {
    let t = tmdb(&s)?;
    if let Some(max) = crate::kids::limit(&s, me.id).await? {
        let row = |name: &'static str| {
            let s = &s;
            async move {
                match t.kids_row(name, 1).await {
                    Ok(found) => crate::kids::only(s, found, Some(max)).await,
                    Err(e) => {
                        tracing::warn!("TMDB discover: {e:#}");
                        Vec::new()
                    }
                }
            }
        };
        let (b, c, d) = tokio::join!(row("popular_movies"), row("popular_shows"), row("upcoming"));
        return Ok(Json(Discover {
            trending: Vec::new(),
            popular_movies: annotate(&s, b).await?,
            popular_shows: annotate(&s, c).await?,
            upcoming: annotate(&s, d).await?,
            can_request_movies: s.radarr.is_some() || crate::media_arr::movies_active(&s).await,
            can_request_shows: s.sonarr.is_some() || crate::media_arr::shows_active(&s).await,
        }));
    }
    let (a, b, c, d) = tokio::join!(
        t.trending(),
        t.popular_movies(),
        t.popular_shows(),
        t.upcoming_movies()
    );
    let ok = |r: anyhow::Result<Vec<Found>>| {
        r.unwrap_or_else(|e| {
            tracing::warn!("TMDB discover: {e:#}");
            Vec::new()
        })
    };
    Ok(Json(Discover {
        trending: annotate(&s, ok(a)).await?,
        popular_movies: annotate(&s, ok(b)).await?,
        popular_shows: annotate(&s, ok(c)).await?,
        upcoming: annotate(&s, ok(d)).await?,
        can_request_movies: s.radarr.is_some() || crate::media_arr::movies_active(&s).await,
        can_request_shows: s.sonarr.is_some() || crate::media_arr::shows_active(&s).await,
    }))
}

#[derive(Deserialize)]
struct RowQuery {
    name: String,
    #[serde(default)]
    page: Option<u32>,
}

/// One page of a Discover row; the app asks for the next page as the row
/// is scrolled.
async fn discover_row(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
    axum::extract::Query(q): axum::extract::Query<RowQuery>,
) -> ApiResult<Vec<Item>> {
    let t = tmdb(&s)?;
    let max = crate::kids::limit(&s, me.id).await?;
    let first = q.page.unwrap_or(1);
    let mut page = first;
    loop {
        let found = if max.is_some() { t.kids_row(&q.name, page).await } else { t.row(&q.name, page).await }
            .map_err(|e| ApiError::BadRequest(format!("TMDB: {e:#}")))?;
        let end = found.is_empty();
        let found = crate::kids::only(&s, found, max).await;
        // An empty page tells the app the row has ended: when the age limit
        // took everything on it, look a little further.
        if !found.is_empty() || end || page >= first + 3 {
            return Ok(Json(annotate(&s, found).await?));
        }
        page += 1;
    }
}

#[derive(Deserialize)]
struct SearchQuery {
    q: String,
}

async fn search(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
    Query(q): Query<SearchQuery>,
) -> ApiResult<Vec<Item>> {
    let words = q.q.trim();
    if words.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let found = tmdb(&s)?.search(words).await.map_err(ApiError::Other)?;
    let found = crate::kids::only(&s, found, crate::kids::limit(&s, me.id).await?).await;
    Ok(Json(annotate(&s, found).await?))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Request {
    pub id: i64,
    pub kind: String,
    pub tmdb_id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub overview: Option<String>,
    #[serde(skip)]
    pub poster_path: Option<String>,
    #[serde(skip)]
    pub backdrop_path: Option<String>,
    #[sqlx(skip)]
    pub poster_url: Option<String>,
    #[sqlx(skip)]
    pub backdrop_url: Option<String>,
    pub status: String,
    pub error: Option<String>,
    /// The seasons picked, as "1,3". None: all of it.
    pub seasons: Option<String>,
    pub requested_by: String,
    #[serde(skip)]
    pub user_id: i64,
    #[sqlx(skip)]
    pub mine: bool,
    pub created_at: String,
    pub available_at: Option<String>,
    #[sqlx(skip)]
    pub library_id: Option<i64>,
    /// How much is downloaded, 0 to 1, while Radarr/Sonarr is fetching it.
    #[sqlx(skip)]
    pub progress: Option<f64>,
}

const REQUEST_SELECT: &str = "SELECT r.id, r.kind, r.tmdb_id, r.title, r.year, r.overview, r.poster_path, r.backdrop_path, \
    r.status, r.error, r.seasons, u.name AS requested_by, r.user_id, r.created_at, r.available_at \
    FROM requests r JOIN users u ON u.id = r.user_id";

async fn finish(s: &AppState, me: i64, mut r: Request) -> Result<Request, sqlx::Error> {
    r.poster_url = image_url(&r.poster_path, "w780");
    r.backdrop_url = image_url(&r.backdrop_path, "w1280");
    r.mine = r.user_id == me;
    r.library_id = library_id(s, &r.kind, r.tmdb_id).await?;
    Ok(r)
}

async fn load(s: &AppState, me: i64, id: i64) -> Result<Request, ApiError> {
    let r = sqlx::query_as::<_, Request>(&format!("{REQUEST_SELECT} WHERE r.id = ?"))
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(finish(s, me, r).await?)
}

/// Everyone's requests that are still on their way, newest first: this is
/// a family server, so everyone can see what is coming. Once something is
/// in the library it drops off the list (the person who asked still gets
/// their "it's here" notice through /api/requests/arrived).
async fn list(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
) -> ApiResult<Vec<Request>> {
    Ok(Json(open_for(&s, me.id).await?))
}

/// The requests of [list], for this person.
pub async fn open_for(s: &AppState, me: i64) -> Result<Vec<Request>, ApiError> {
    let rows = sqlx::query_as::<_, Request>(&format!(
        "{REQUEST_SELECT} WHERE r.status != 'available' ORDER BY r.created_at DESC LIMIT 200"
    ))
    .fetch_all(&s.db)
    .await?;
    let busy = if rows.iter().any(|r| r.status == "sent") { downloading(s).await } else { Default::default() };
    let max = crate::kids::limit(s, me).await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        if let (Some(max), false) = (max, r.user_id == me) {
            let kind = if r.kind == "movie" { "movie" } else { "show" };
            if !crate::kids::fits(s, kind, r.tmdb_id, max).await {
                continue;
            }
        }
        let mut r = finish(s, me, r).await?;
        if r.status == "sent" {
            r.progress = busy.progress(s, &r.kind, r.tmdb_id).await;
            if r.progress.is_some() {
                r.status = "downloading".into();
            } else if r.library_id.is_none() && getting_ready(s, &r.kind, r.tmdb_id).await? {
                r.status = "preparing".into();
            }
        }
        out.push(r);
    }
    Ok(out)
}

/// What Radarr (by TMDB id), Sonarr (by TVDB id), and the built-in manager
/// (by TMDB id) are downloading now.
#[derive(Clone, Default)]
struct Busy {
    films: std::collections::HashMap<i64, f64>,
    shows: std::collections::HashMap<i64, f64>,
    shows_tmdb: std::collections::HashMap<i64, f64>,
}

impl Busy {
    async fn progress(&self, s: &AppState, kind: &str, tmdb_id: i64) -> Option<f64> {
        if kind == "movie" {
            return self.films.get(&tmdb_id).copied();
        }
        if let Some(&p) = self.shows_tmdb.get(&tmdb_id) {
            return Some(p);
        }
        if self.shows.is_empty() {
            return None;
        }
        let tvdb = s.tmdb.as_ref()?.tvdb_id(tmdb_id).await.ok()??;
        self.shows.get(&tvdb).copied()
    }
}

/// Asked at most every 10 seconds, and never waited for more than 3: the
/// list has to open even when Radarr or Sonarr is down.
async fn downloading(s: &AppState) -> Busy {
    static LAST: tokio::sync::Mutex<Option<(std::time::Instant, Busy)>> = tokio::sync::Mutex::const_new(None);
    let mut last = LAST.lock().await;
    if let Some((at, b)) = &*last {
        if at.elapsed().as_secs() < 10 {
            return b.clone();
        }
    }
    let ((mut films, shows), (native_films, shows_tmdb)) = tokio::join!(
        async { tokio::join!(queue(s.radarr.as_ref(), true), queue(s.sonarr.as_ref(), false)) },
        crate::media_arr::downloading_progress(s),
    );
    films.extend(native_films);
    let b = Busy { films, shows, shows_tmdb };
    *last = Some((std::time::Instant::now(), b.clone()));
    b
}

async fn queue(arr: Option<&crate::arr::ArrClient>, films: bool) -> std::collections::HashMap<i64, f64> {
    let Some(arr) = arr else { return Default::default() };
    match tokio::time::timeout(std::time::Duration::from_secs(3), arr.downloading(films)).await {
        Ok(Ok(m)) => m,
        _ => Default::default(),
    }
}

#[derive(Deserialize)]
struct NewRequest {
    kind: String,
    tmdb_id: i64,
    /// For a show: only these. Left out: all of it. Also how more seasons
    /// of a show that is here or asked for already are added.
    #[serde(default)]
    seasons: Option<Vec<i64>>,
}

#[derive(Deserialize)]
struct SeasonsQuery {
    tmdb_id: Option<i64>,
    /// A show in the library, instead of its TMDB number.
    show_id: Option<i64>,
}

/// The seasons to pick from. An empty list: there is nothing to pick.
async fn show_seasons(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
    Query(q): Query<SeasonsQuery>,
) -> ApiResult<crate::seasons::Seasons> {
    let tmdb_id = match (q.tmdb_id, q.show_id) {
        (Some(id), _) => id,
        (None, Some(show)) => {
            // Without Sonarr a show that is here can't get more of itself.
            let found: Option<(Option<i64>,)> = sqlx::query_as("SELECT tmdb_id FROM shows WHERE id = ?")
                .bind(show)
                .fetch_optional(&s.db)
                .await?;
            let shows_ok = s.sonarr.is_some() || crate::media_arr::shows_active(&s).await;
            match found.ok_or(ApiError::NotFound)?.0 {
                Some(id) if shows_ok => id,
                _ => return Ok(Json(crate::seasons::Seasons { tmdb_id: 0, seasons: Vec::new() })),
            }
        }
        _ => return Err(ApiError::BadRequest("which show?".into())),
    };
    crate::kids::check_request(&s, me.id, "show", tmdb_id).await?;
    Ok(Json(crate::seasons::Seasons { tmdb_id, seasons: crate::seasons::list(&s, tmdb_id).await? }))
}

async fn create(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
    Json(body): Json<NewRequest>,
) -> Result<(StatusCode, Json<Request>), ApiError> {
    let kind = match body.kind.as_str() {
        "movie" => "movie",
        "show" | "tv" => "show",
        _ => return Err(ApiError::BadRequest("kind must be movie or show".into())),
    };
    crate::kids::check_request(&s, me.id, kind, body.tmdb_id).await?;
    let seasons = match body.seasons {
        Some(l) if kind == "show" => {
            if l.is_empty() || l.len() > 100 || l.iter().any(|n| !(1..=10_000).contains(n)) {
                return Err(ApiError::BadRequest("pick at least one season".into()));
            }
            Some(l)
        }
        _ => None,
    };
    let old: Option<(i64, String, Option<String>)> =
        sqlx::query_as("SELECT id, status, seasons FROM requests WHERE kind = ? AND tmdb_id = ?")
            .bind(kind)
            .bind(body.tmdb_id)
            .fetch_optional(&s.db)
            .await?;
    let here = library_id(&s, kind, body.tmdb_id).await?.is_some();
    let Some(mut picked) = seasons else {
        if let Some((id, _, _)) = old {
            return Ok((StatusCode::OK, Json(load(&s, me.id, id).await?)));
        }
        if here {
            return Err(ApiError::BadRequest("that is already in the library".into()));
        }
        return add(&s, &me, kind, body.tmdb_id, None).await;
    };
    if old.is_some() || here {
        // Only what isn't here or on its way yet.
        let known = crate::seasons::list(&s, body.tmdb_id).await?;
        if !known.is_empty() {
            picked.retain(|n| known.iter().any(|k| k.number == *n && k.state == "open"));
        }
        if picked.is_empty() {
            return match old {
                Some((id, _, _)) => Ok((StatusCode::OK, Json(load(&s, me.id, id).await?))),
                None => Err(ApiError::BadRequest("those seasons are already here or asked for".into())),
            };
        }
    }
    let Some((id, status, before)) = old else {
        return add(&s, &me, kind, body.tmdb_id, Some(picked)).await;
    };
    if !me.is_admin {
        crate::safety::may_request(me.id)?;
    }
    // What is still on its way stays on the list. Once it has arrived, the
    // list is the new round, and whoever asks now gets the notice.
    let arrived = status == "available";
    let all = match (arrived, before) {
        (false, Some(before)) => Some(crate::seasons::join(&[crate::seasons::parse(&before), picked.clone()].concat())),
        (false, None) if status != "failed" => None,
        _ => Some(crate::seasons::join(&picked)),
    };
    let had = match &all {
        Some(l) => crate::seasons::visible(&s, body.tmdb_id, &crate::seasons::parse(l)).await?,
        None => 0,
    };
    let t = now();
    sqlx::query(
        "UPDATE requests SET seasons = ?, seasons_had = ?, status = 'requested', error = NULL, updated_at = ? WHERE id = ?",
    )
    .bind(&all)
    .bind(had)
    .bind(&t)
    .bind(id)
    .execute(&s.db)
    .await?;
    if arrived {
        sqlx::query("UPDATE requests SET user_id = ?, created_at = ?, available_at = NULL, seen_at = NULL WHERE id = ?")
            .bind(me.id)
            .bind(&t)
            .bind(id)
            .execute(&s.db)
            .await?;
    }
    LOOKED_FOR.lock().unwrap().remove(&id);
    let r = load(&s, me.id, id).await?;
    tracing::info!("{} requested more of {:?}: seasons {}", me.name, r.title, crate::seasons::join(&picked));
    crate::activity::log(&s.db, "request", format!("{} asked for {} (seasons {}).", me.name, r.title, crate::seasons::join(&picked))).await;
    send(&s, id).await;
    Ok((StatusCode::OK, Json(load(&s, me.id, id).await?)))
}

/// A request for something nobody has asked for before.
async fn add(
    s: &AppState,
    me: &crate::auth::User,
    kind: &'static str,
    tmdb_id: i64,
    seasons: Option<Vec<i64>>,
) -> Result<(StatusCode, Json<Request>), ApiError> {
    if !me.is_admin {
        crate::safety::may_request(me.id)?;
    }
    let f = tmdb(s)?
        .found(kind, tmdb_id)
        .await
        .map_err(ApiError::Other)?;
    let had = match &seasons {
        Some(l) => crate::seasons::visible(s, tmdb_id, l).await?,
        None => 0,
    };
    let seasons = seasons.map(|l| crate::seasons::join(&l));
    let t = now();
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO requests (user_id, kind, tmdb_id, title, year, overview, poster_path, backdrop_path, seasons, seasons_had, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(me.id)
    .bind(kind)
    .bind(f.tmdb_id)
    .bind(&f.title)
    .bind(f.year)
    .bind(&f.overview)
    .bind(&f.poster_path)
    .bind(&f.backdrop_path)
    .bind(&seasons)
    .bind(had)
    .bind(&t)
    .bind(&t)
    .fetch_one(&s.db)
    .await?;
    tracing::info!("{} requested {kind} {:?}", me.name, f.title);
    let which = seasons.map(|l| format!(" (seasons {l})")).unwrap_or_default();
    crate::activity::log(&s.db, "request", format!("{} asked for {}{}{which}.", me.name, f.title, f.year.map(|y| format!(" ({y})")).unwrap_or_default())).await;
    send(s, id).await;
    Ok((StatusCode::CREATED, Json(load(s, me.id, id).await?)))
}

/// Hands one request to Radarr or Sonarr and records how it went.
pub async fn send(s: &AppState, id: i64) {
    let Ok(Some((kind, tmdb_id, seasons))) =
        sqlx::query_as::<_, (String, i64, Option<String>)>("SELECT kind, tmdb_id, seasons FROM requests WHERE id = ?")
            .bind(id)
            .fetch_optional(&s.db)
            .await
    else {
        return;
    };
    let result: anyhow::Result<bool> = async {
        if kind == "movie" {
            if crate::media_arr::movies_active(s).await {
                crate::media_arr::add_or_monitor_movie(s, tmdb_id, None, None, None, true, true).await?;
                return Ok(true);
            }
            let Some(radarr) = &s.radarr else {
                return Ok(false);
            };
            radarr.add_movie(tmdb_id).await?;
        } else {
            let parsed_seasons = seasons.map(|l| crate::seasons::parse(&l));
            if crate::media_arr::shows_active(s).await {
                crate::media_arr::add_or_monitor_show(
                    s,
                    tmdb_id,
                    parsed_seasons.as_deref(),
                    None,
                    None,
                    None,
                    true,
                    true,
                    true,
                )
                .await?;
                return Ok(true);
            }
            let Some(sonarr) = &s.sonarr else {
                return Ok(false);
            };
            let tmdb = s
                .tmdb
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("no TMDB key"))?;
            let tvdb = tmdb.tvdb_id(tmdb_id).await?.ok_or_else(|| {
                anyhow::anyhow!("this show has no TVDB id yet, so Sonarr can't add it")
            })?;
            sonarr.add_show(tvdb, parsed_seasons.as_deref()).await?;
        }
        Ok(true)
    }
    .await;
    let (status, error) = match result {
        Ok(true) => ("sent", None),
        // Radarr/Sonarr not set up yet: keep it, it is sent once they are.
        Ok(false) => ("requested", None),
        Err(e) => {
            tracing::warn!("request {id}: {e:#}");
            ("failed", Some(format!("{e:#}")))
        }
    };
    let _ = sqlx::query("UPDATE requests SET status = ?, error = ?, updated_at = ? WHERE id = ? AND status != 'available'")
        .bind(status)
        .bind(error)
        .bind(now())
        .bind(id)
        .execute(&s.db)
        .await;
}

async fn retry(
    State(s): State<AppState>,
    AdminUser(me): AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<Request> {
    send(&s, id).await;
    Ok(Json(load(&s, me.id, id).await?))
}

async fn remove(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let r = load(&s, me.id, id).await?;
    if !r.mine && !me.is_admin {
        return Err(ApiError::Forbidden);
    }
    sqlx::query("DELETE FROM requests WHERE id = ?")
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

/// My requests that have arrived and I have not been told about yet.
async fn arrived(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
) -> ApiResult<Vec<Request>> {
    let rows = sqlx::query_as::<_, Request>(&format!(
        "{REQUEST_SELECT} WHERE r.user_id = ? AND r.status = 'available' AND r.seen_at IS NULL ORDER BY r.available_at DESC"
    ))
    .bind(me.id)
    .fetch_all(&s.db)
    .await?;
    let mut out = Vec::with_capacity(rows.len());
    for r in rows {
        out.push(finish(&s, me.id, r).await?);
    }
    Ok(Json(out))
}

async fn seen(
    State(s): State<AppState>,
    CurrentUser(me, _): CurrentUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    sqlx::query("UPDATE requests SET seen_at = ? WHERE id = ? AND user_id = ?")
        .bind(now())
        .bind(id)
        .bind(me.id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize)]
struct Services {
    radarr: Option<String>,
    sonarr: Option<String>,
    radarr_error: Option<String>,
    sonarr_error: Option<String>,
}

/// For the Admin: are Radarr and Sonarr set up and reachable?
async fn services(State(s): State<AppState>, AdminUser(_): AdminUser) -> ApiResult<Services> {
    let check = |c: Option<crate::arr::ArrClient>, native: bool| async move {
        if native {
            return (Some("Built-in".to_string()), None);
        }
        match c {
            None => (None, Some("not set up".to_string())),
            Some(c) => match c.check().await {
                Ok(v) => (Some(v), None),
                Err(e) => (None, Some(format!("{e:#}"))),
            },
        }
    };
    let (nm, ns) = tokio::join!(
        crate::media_arr::movies_active(&s),
        crate::media_arr::shows_active(&s),
    );
    let ((radarr, radarr_error), (sonarr, sonarr_error)) =
        tokio::join!(check(s.radarr.clone(), nm), check(s.sonarr.clone(), ns));
    Ok(Json(Services {
        radarr,
        sonarr,
        radarr_error,
        sonarr_error,
    }))
}

fn valid_image(size: &str, file: &str) -> bool {
    matches!(size, "w185" | "w342" | "w500" | "w780" | "w1280")
        && file.len() < 80
        && file
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
        && !file.starts_with('.')
        && (file.ends_with(".jpg") || file.ends_with(".png"))
}

/// TMDB art for search results, cached on the server so the apps only
/// ever talk to Lunarwave.
async fn image(
    State(s): State<AppState>,
    Path((seal, size, file)): Path<(String, String, String)>,
) -> Result<Response, ApiError> {
    // Only addresses this server handed out (see sized.rs).
    if !crate::auth::same(seal.as_bytes(), crate::sized::seal(&format!("{size}/{file}")).as_bytes()) {
        return Err(ApiError::NotFound);
    }
    if !valid_image(&size, &file) {
        return Err(ApiError::NotFound);
    }
    let dir = s.config.images_dir().join("tmdb");
    let name = tmdb(&s)?
        .cache_found_image(&size, &file, &dir)
        .await
        .map_err(|_| ApiError::NotFound)?;
    let bytes = tokio::fs::read(dir.join(name))
        .await
        .map_err(|_| ApiError::NotFound)?;
    let ct = if file.ends_with(".png") {
        "image/png"
    } else {
        "image/jpeg"
    };
    Ok((
        [
            (header::CONTENT_TYPE, ct),
            (header::CACHE_CONTROL, "public, max-age=604800"),
        ],
        bytes,
    )
        .into_response())
}

/// Marks requests as here once their film or show is in the library,
/// asks Radarr/Sonarr whether a download has finished (and scans when
/// one has), and sends requests saved before Radarr/Sonarr were set up.
pub async fn check_requests(s: &AppState) -> anyhow::Result<()> {
    mark_arrived(s).await?;
    let open: Vec<(i64, String, i64, String, Option<String>, Option<String>)> = sqlx::query_as(
        "SELECT id, kind, tmdb_id, status, error, seasons FROM requests WHERE status != 'available'",
    )
    .fetch_all(&s.db)
    .await?;
    let mut downloaded = false;
    for (id, kind, tmdb_id, status, error, seasons) in &open {
        match status.as_str() {
            "requested" => send(s, *id).await,
            // Radarr/Sonarr didn't answer (a restart, an update): try again.
            "failed" if error.as_deref().is_some_and(|e| e.contains("could not reach")) => send(s, *id).await,
            "sent" => {
                let has = if kind == "movie" {
                    if crate::media_arr::movies_active(s).await {
                        crate::media_arr::movie_has_file(s, *tmdb_id).await
                    } else {
                        match &s.radarr {
                            Some(r) => r.movie_has_file(*tmdb_id).await.unwrap_or(false),
                            None => false,
                        }
                    }
                } else {
                    let parsed_seasons = seasons.as_deref().map(crate::seasons::parse);
                    if crate::media_arr::shows_active(s).await {
                        crate::media_arr::show_has_files(s, *tmdb_id, parsed_seasons.as_deref()).await
                    } else {
                        match (&s.sonarr, &s.tmdb) {
                            (Some(sonarr), Some(tmdb)) => match tmdb.tvdb_id(*tmdb_id).await {
                                Ok(Some(tvdb)) => sonarr.show_has_files(tvdb, parsed_seasons.as_deref()).await.unwrap_or(false),
                                _ => false,
                            },
                            _ => false,
                        }
                    }
                };
                // Once each: a file the library can't recognise would
                // otherwise start a scan every five minutes for ever.
                downloaded |= has && LOOKED_FOR.lock().unwrap().insert(*id);
            }
            _ => {}
        }
    }
    if downloaded {
        // The file is on disk: scan now instead of waiting for the hourly scan.
        crate::scanner::scan(s).await?;
    }
    Ok(())
}

/// Requests whose download already started a scan of its own.
static LOOKED_FOR: std::sync::LazyLock<std::sync::Mutex<std::collections::HashSet<i64>>> = std::sync::LazyLock::new(Default::default);

/// After a scan: anything requested that is now in the library is here.
pub async fn mark_arrived(s: &AppState) -> anyhow::Result<()> {
    let t = now();
    let here: Vec<(String,)> = sqlx::query_as(
        "UPDATE requests SET status = 'available', error = NULL, available_at = ?, updated_at = ? \
         WHERE status != 'available' AND ( \
           (kind = 'movie' AND tmdb_id IN (SELECT tmdb_id FROM movies WHERE missing = 0 AND tmdb_id IS NOT NULL AND id NOT IN (SELECT id FROM hidden_movies))) OR \
           (kind = 'show' AND seasons IS NULL AND tmdb_id IN (SELECT tmdb_id FROM shows WHERE missing = 0 AND tmdb_id IS NOT NULL AND id NOT IN (SELECT id FROM hidden_shows))) OR \
           (kind = 'show' AND seasons IS NOT NULL AND seasons_had < (SELECT COUNT(DISTINCT e.season * 10000 + e.episode) FROM episodes e JOIN shows sh ON sh.id = e.show_id \
              WHERE sh.tmdb_id = requests.tmdb_id AND sh.missing = 0 AND e.missing = 0 AND e.id NOT IN (SELECT id FROM hidden_episodes) \
              AND instr(',' || requests.seasons || ',', ',' || e.season || ',') > 0))) \
         RETURNING title",
    )
    .bind(&t)
    .bind(&t)
    .fetch_all(&s.db)
    .await?;
    for (title,) in here {
        crate::activity::log(&s.db, "arrived", format!("{title} arrived in the library.")).await;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::valid_image;

    #[test]
    fn image_names_are_checked() {
        assert!(valid_image("w342", "abc123_X-y.jpg"));
        assert!(!valid_image("w342", "../secret.jpg"));
        assert!(!valid_image("original", "a.jpg"));
        assert!(!valid_image("w342", "a.txt"));
    }
}
