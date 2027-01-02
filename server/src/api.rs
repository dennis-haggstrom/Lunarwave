//! The HTTP API the Lunarwave apps talk to.

use axum::extract::{Path, Query, Request, State};
use axum::http::StatusCode;
use axum::response::{IntoResponse, Response};
use axum::routing::{get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use tower_http::compression::predicate::{NotForContentType, Predicate, SizeAbove};
use tower_http::compression::CompressionLayer;
use tower_http::services::ServeDir;
use tower_http::trace::TraceLayer;

use crate::auth::{self, AdminUser, CurrentUser, User};
use crate::error::ApiError;
use crate::{AppState, now, scanner};

type ApiResult<T> = Result<Json<T>, ApiError>;

pub fn router(state: AppState) -> Router {
    let images = ServeDir::new(state.config.images_dir());
    Router::new()
        .route("/", get(status_page))
        .route("/web/fonts/{name}", get(web_font))
        .route(
            "/icon.png",
            get(|| async { png(include_bytes!("icon.png")) }),
        )
        .route(
            "/favicon.png",
            get(|| async { png(include_bytes!("favicon.png")) }),
        )
        .route("/api/health", get(health))
        .route("/api/streams", get(streams))
        .route("/api/setup", post(setup))
        .route("/api/auth/login", post(login))
        .route("/api/auth/logout", post(logout))
        .route("/api/auth/switch", post(switch_person))
        .route("/api/profiles", get(profiles))
        .route("/api/me", get(me))
        .route("/api/me/links", get(links))
        .route("/api/home", get(home))
        .route("/api/movies", get(list_movies))
        .route("/api/movies/{id}", get(get_movie))
        .route("/api/collections", get(list_collections))
        .route("/api/collections/{id}", get(get_collection))
        .route("/api/movies/{id}/stream", get(stream_movie))
        .route("/api/movies/{id}/progress", put(save_progress))
        .route("/api/movies/{id}/watched", post(set_watched))
        .route("/api/library/scan", post(start_scan))
        .route("/api/library/status", get(scan_status))
        .route("/api/users", get(list_users).post(create_user))
        .route("/api/movies/{id}/convert", get(convert_movie))
        .route("/api/movies/{id}/subtitles", get(movie_subs))
        .route("/api/movies/{id}/audio", get(movie_audio))
        .route("/api/movies/{id}/video", get(movie_video))
        .route("/api/movies/{id}/subtitles/{index}", get(movie_sub_file))
        .route("/api/movies/{id}/picture-sub/{stream}", get(movie_picture_sub))
        .merge(crate::api_shows::routes())
        .merge(crate::app_updates::routes())
        .merge(crate::thumbs::routes())
        .merge(crate::formats::routes())
        .merge(crate::together::routes())
        .merge(crate::mine::routes())
        .merge(crate::bugs::routes())
        .merge(crate::remote::routes())
        .merge(crate::look::routes())
        .merge(crate::safety::routes())
        .merge(crate::preview::routes())
        .merge(crate::recap::routes())
        .merge(crate::release::routes())
        .merge(crate::small::routes())
        .merge(crate::keyframes::routes())
        .merge(crate::picture_check::routes())
        .merge(crate::api_requests::routes())
        .merge(crate::api_livetv::routes())
        .merge(crate::api_accounts::routes())
        .merge(crate::api_admin::routes())
        .merge(crate::activity::routes())
        .merge(crate::version::routes())
        .merge(crate::updates::routes())
        .merge(crate::details::routes())
        .merge(crate::find::routes())
        .merge(crate::removal::routes())
        .merge(crate::cleanup::routes())
        .merge(crate::tizen::routes())
        .merge(crate::eye::routes())
        .merge(crate::api_hooks::routes())
        .merge(crate::arr_view::routes())
        .merge(crate::media_arr::api::routes())
        .merge(crate::subcheck::routes())
        .merge(crate::subfix::routes())
        .merge(crate::prepare::routes())
        .merge(crate::versions::routes())
        .merge(crate::processing::api::routes())
        .merge(crate::words::routes())
        .nest_service("/images", images)
        .layer(axum::middleware::from_fn(crate::unchanged::unchanged))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            access_guard,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::words::speak,
        ))
        .layer(axum::middleware::from_fn_with_state(
            state.clone(),
            crate::sized::sized_images,
        ))
        .layer(axum::middleware::from_fn(crate::protect::protect))
        // Lists, pages and subtitles go out compressed (a 1,500-film list is
        // ~580 kB as it is, ~60 kB in gzip). Never video, sound, pictures,
        // app files or live event streams: those are big, already packed,
        // or must flow as they come.
        .layer(
            CompressionLayer::new().compress_when(
                SizeAbove::new(1024)
                    .and(NotForContentType::IMAGES)
                    .and(NotForContentType::SSE)
                    .and(NotForContentType::GRPC)
                    .and(NotForContentType::const_new("video/"))
                    .and(NotForContentType::const_new("audio/"))
                    .and(NotForContentType::const_new("application/octet-stream"))
                    .and(NotForContentType::const_new("application/vnd.android"))
                    .and(NotForContentType::const_new("application/zip"))
                    .and(NotForContentType::const_new("application/widget"))
                    .and(NotForContentType::const_new("application/gzip"))
                    .and(NotForContentType::const_new("application/x-")),
            ),
        )
        .layer(TraceLayer::new_for_http())
        .with_state(state)
}

// ---------- server and accounts ----------

/// The film, episode, show or channel a path is about:
/// `/api/movies/12/stream`, `/api/thumbs/episode/7/0`. Err: a number written in a way we don't read
/// the same as the handlers might, so better not answered.
fn item_of(path: &str) -> Result<Option<(&'static str, i64)>, ()> {
    let mut p = path.trim_start_matches('/').split('/');
    if p.next() != Some("api") {
        return Ok(None);
    }
    let kind = match p.next() {
        Some("movies") => "movie",
        Some("shows") => "show",
        Some("episodes") => "episode",
        Some("thumbs") => match p.next() {
            Some("movie") => "movie",
            Some("episode") => "episode",
            _ => return Err(()),
        },
        Some("livetv") => match p.next() {
            Some("channels") => "channel",
            _ => return Ok(None),
        },
        _ => return Ok(None),
    };
    match p.next() {
        Some(id) if id.contains('%') => Err(()),
        // Not a number ("/api/episodes/new"): a list, which filters itself.
        id => Ok(id.and_then(|i| i.parse().ok()).map(|i| (kind, i))),
    }
}

/// Is this film, show or episode rated for someone up to `age`? As in the
/// lists: what has no rating isn't.
async fn fit_for(s: &AppState, kind: &str, id: i64, age: i64) -> Result<bool, sqlx::Error> {
    let sql = match kind {
        "movie" => "SELECT age FROM movies WHERE id = ?",
        "show" => "SELECT age FROM shows WHERE id = ?",
        _ => "SELECT s.age FROM episodes e JOIN shows s ON s.id = e.show_id WHERE e.id = ?",
    };
    let row: Option<(Option<i64>,)> = sqlx::query_as(sql).bind(id).fetch_optional(&s.db).await?;
    Ok(row.and_then(|r| r.0).is_some_and(|a| a <= age))
}

/// Films, Shows and Live TV each need the person's access to them, and a
/// kids profile gets nothing above its age, also when asked for directly
/// (streams, subtitles, timeline pictures). The Admin's own Live TV
/// settings stay theirs.
async fn access_guard(
    State(s): State<AppState>,
    mut req: Request,
    next: axum::middleware::Next,
) -> Response {
    let path = req.uri().path();
    let mut known = None;
    let need: Option<fn(&User) -> bool> = if path.starts_with("/api/movies") || path.starts_with("/api/thumbs/movie") {
        Some(|u| u.can_films)
    } else if path.starts_with("/api/shows") || path.starts_with("/api/episodes") || path.starts_with("/api/thumbs") {
        Some(|u| u.can_shows)
    } else if path.starts_with("/api/livetv/channels")
        || path.starts_with("/api/livetv/guide")
        || path == "/api/livetv/countries"
    {
        Some(|u| u.can_livetv)
    } else {
        None
    };
    if let Some(allowed) = need {
        if let Some(token) = auth::token_of(req.headers(), req.uri()) {
            match auth::who(&s, &token, req.method(), path).await {
                Ok(Some(x)) => {
                    if !allowed(&x.user) {
                        return ApiError::BadRequest("you don't have access to that".into())
                            .into_response();
                    }
                    if let Some(age) = x.max_age {
                        let fits = match item_of(path) {
                            Ok(Some(("channel", id))) => crate::kids::may_watch(&s, age, id).await,
                            Ok(None) => Ok(true),
                            Ok(Some((kind, id))) => fit_for(&s, kind, id, age).await,
                            Err(()) => Ok(false),
                        };
                        match fits {
                            Ok(true) => {}
                            Ok(false) => return ApiError::NotFound.into_response(),
                            Err(e) => return ApiError::Db(e).into_response(),
                        }
                    }
                    known = Some(auth::Known(token, x));
                }
                // Nobody (or the read-only key): the handler decides.
                Ok(None) => {}
                Err(e) => return ApiError::Db(e).into_response(),
            }
        }
    }
    // The handler needn't look the sign-in up a second time.
    if let Some(k) = known {
        req.extensions_mut().insert(k);
    }
    next.run(req).await
}

/// The round icon, e.g. for Unraid's container Icon URL.
fn png(bytes: &'static [u8]) -> Response {
    (
        [
            (axum::http::header::CONTENT_TYPE, "image/png"),
            (axum::http::header::CACHE_CONTROL, "public, max-age=86400"),
        ],
        bytes,
    )
        .into_response()
}

/// What you see when you open the server's address in a browser: the
/// web page (sign in, Admin overview, people, requests, live TV).
async fn status_page() -> Response {
    crate::protect::page(&crate::words::INDEX)
}

async fn web_font(Path(name): Path<String>) -> Result<Response, ApiError> {
    let (bytes, kind): (&'static [u8], &str) = match name.as_str() {
        "Inter-Regular.otf" => (include_bytes!("web/fonts/Inter-Regular.otf"), "font/otf"),
        "Inter-SemiBold.otf" => (include_bytes!("web/fonts/Inter-SemiBold.otf"), "font/otf"),
        "Outfit-SemiBold.ttf" => (
            include_bytes!("web/fonts/Outfit-SemiBold.ttf"),
            "font/ttf",
        ),
        _ => return Err(ApiError::NotFound),
    };
    Ok((
        [
            (axum::http::header::CONTENT_TYPE, kind),
            (axum::http::header::CACHE_CONTROL, "public, max-age=604800"),
        ],
        bytes,
    )
        .into_response())
}

#[derive(Serialize)]
struct Health {
    name: &'static str,
    /// Empty for strangers, who also don't get the rest.
    version: &'static str,
    setup_needed: bool,
    #[serde(flatten)]
    inside: Option<Inside>,
}

#[derive(Serialize)]
struct Inside {
    film_count: i64,
    can_request_movies: bool,
    can_request_shows: bool,
    /// What converts video for devices that can't play AV1.
    converter: &'static str,
}

async fn health(State(s): State<AppState>, who: Result<CurrentUser, ApiError>) -> ApiResult<Health> {
    let (count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM users")
        .fetch_one(&s.db)
        .await?;
    // The apps ask this before anyone has signed in, and the container's
    // health check without ever signing in.
    let inside = match who {
        Ok(_) => Some(Inside {
            film_count: sqlx::query_scalar("SELECT COUNT(*) FROM movies WHERE missing = 0").fetch_one(&s.db).await?,
            can_request_movies: s.radarr.is_some() || crate::media_arr::movies_active(&s).await,
            can_request_shows: s.sonarr.is_some() || crate::media_arr::shows_active(&s).await,
            converter: crate::media::hardware(&s.config).label(),
        }),
        Err(_) => None,
    };
    Ok(Json(Health {
        name: "Lunarwave",
        version: if inside.is_some() { env!("CARGO_PKG_VERSION") } else { "" },
        setup_needed: count == 0,
        inside,
    }))
}

#[derive(Deserialize)]
struct Credentials {
    name: String,
    password: String,
    device: Option<String>,
    /// Two-step sign-in: the authenticator app's code or a recovery code.
    code: Option<String>,
}

#[derive(Serialize)]
pub(crate) struct LoginResponse {
    pub(crate) token: String,
    pub(crate) user: User,
}

#[derive(Deserialize)]
struct LinksFor {
    /// "page": also for what a web page opens by address.
    r#for: Option<String>,
}

#[derive(Serialize)]
struct Links {
    key: String,
    /// How long it works.
    seconds: i64,
}

/// A key to put in the address of a film, channel or picture (as `?token=`),
/// so the sign-in itself never stands in one: addresses end up in logs and
/// on the Chromecast.
async fn links(
    State(s): State<AppState>,
    CurrentUser(_, kept): CurrentUser,
    Query(q): Query<LinksFor>,
) -> Result<Response, ApiError> {
    let id = match crate::look::public_id(&kept) {
        Some(id) => id,
        None => sqlx::query_scalar::<_, Option<String>>("SELECT public_id FROM sessions WHERE token = ?")
            .bind(kept)
            .fetch_optional(&s.db)
            .await?
            .flatten()
            .ok_or(ApiError::NotFound)?,
    };
    let key = auth::link_key(&s.link_secret, &id, q.r#for.as_deref() == Some("page"));
    Ok(([(axum::http::header::CACHE_CONTROL, "no-store")], Json(Links { key, seconds: auth::LINK_HOURS * 3600 })).into_response())
}

pub(crate) async fn new_session(
    s: &AppState,
    user: User,
    device: Option<String>,
) -> ApiResult<LoginResponse> {
    let token = auth::new_token();
    sqlx::query("INSERT INTO sessions (token, user_id, device, created_at, last_seen, public_id) VALUES (?, ?, ?, ?, ?, ?)")
        .bind(auth::stored(&token))
        .bind(user.id)
        .bind(device.map(|d| crate::safety::clean_device(&d)))
        .bind(now())
        .bind(now())
        .bind(&auth::new_token()[..24])
        .execute(&s.db)
        .await?;
    Ok(Json(LoginResponse { token, user }))
}

#[derive(Deserialize)]
struct Switch {
    user_id: i64,
    device: Option<String>,
}

#[derive(Serialize, sqlx::FromRow)]
struct Profile {
    id: i64,
    name: String,
    kid: bool,
    keeper: bool,
    pin: bool,
}

/// The faces for "Who's watching?" on an Admin's device, also while the
/// Admin's own sign-in waits for its PIN.
async fn profiles(State(s): State<AppState>, _: AdminUser) -> ApiResult<Vec<Profile>> {
    Ok(Json(
        sqlx::query_as("SELECT id, name, max_age IS NOT NULL AS kid, is_admin AS keeper, pin_hash IS NOT NULL AS pin FROM users ORDER BY name")
            .fetch_all(&s.db)
            .await?,
    ))
}

/// "Who's watching?" on a shared TV: the Admin's device may sign in as
/// anyone in the family without their password. Whoever has a PIN still
/// has to type it (their new sign-in starts locked), and the Admin's own
/// sign-in locks behind them.
async fn switch_person(
    State(s): State<AppState>,
    AdminUser(keeper): AdminUser,
    CurrentUser(_, token): CurrentUser,
    Json(w): Json<Switch>,
) -> ApiResult<LoginResponse> {
    let user = auth::user_by_id(&s.db, w.user_id)
        .await?
        .ok_or(ApiError::NotFound)?;
    let pin: bool = sqlx::query_scalar("SELECT pin_hash IS NOT NULL FROM users WHERE id = ?").bind(user.id).fetch_one(&s.db).await?;
    // A locked Admin is no way to another Admin without a PIN.
    if user.is_admin && !pin && user.id != keeper.id && crate::mine::is_locked(&s.db, &token).await? {
        return Err(ApiError::Locked);
    }
    crate::activity::log(&s.db, "signin", format!("{} switched to {} on {}.", keeper.name, user.name, w.device.as_deref().unwrap_or("a device"))).await;
    let new = new_session(&s, user, w.device).await?;
    if pin {
        crate::mine::lock_session(&s.db, &auth::stored(&new.token)).await?;
    }
    if new.user.id != keeper.id {
        crate::mine::lock_session(&s.db, &token).await?;
    }
    Ok(new)
}

/// For new passwords; the ones people already have keep working.
pub(crate) fn check_password(p: &str) -> Result<(), ApiError> {
    if p.chars().count() < 10 {
        return Err(ApiError::BadRequest(
            "the password needs at least 10 characters. A few words in a row are easy to remember".into(),
        ));
    }
    if p.chars().all(|c| Some(c) == p.chars().next()) {
        return Err(ApiError::BadRequest("that password is too easy to guess".into()));
    }
    Ok(())
}

fn check_new_account(c: &Credentials) -> Result<(), ApiError> {
    if c.name.trim().is_empty() {
        return Err(ApiError::BadRequest("a name is needed".into()));
    }
    check_password(&c.password)
}

/// First run only: creates the Admin (admin) account.
async fn setup(State(s): State<AppState>, crate::safety::From(from): crate::safety::From, Json(c): Json<Credentials>) -> ApiResult<LoginResponse> {
    check_new_account(&c)?;
    let taken: bool = sqlx::query_scalar("SELECT EXISTS (SELECT 1 FROM users)").fetch_one(&s.db).await?;
    if taken {
        return Err(ApiError::Forbidden);
    }
    // Looks and writes in one go: a transaction that looks first fails with "database is
    // locked" while the first scan writes, as it does on a new server.
    let made = sqlx::query(
        "INSERT INTO users (name, password_hash, is_admin, created_at) SELECT ?, ?, 1, ? WHERE NOT EXISTS (SELECT 1 FROM users)",
    )
    .bind(c.name.trim())
    .bind(auth::hash_password(&c.password)?)
    .bind(now())
    .execute(&s.db)
    .await?;
    if made.rows_affected() == 0 {
        return Err(ApiError::Forbidden);
    }
    let id = made.last_insert_rowid();
    let user = auth::user_by_id(&s.db, id)
        .await?
        .ok_or(ApiError::NotFound)?;
    crate::safety::remember_device(&s.db, user.id, c.device.as_deref(), from).await?;
    new_session(&s, user, c.device).await
}

async fn login(
    State(s): State<AppState>,
    crate::safety::From(from): crate::safety::From,
    Json(c): Json<Credentials>,
) -> ApiResult<LoginResponse> {
    crate::safety::may_try_password(from)?;
    let row: Option<(i64, String, bool, String)> =
        sqlx::query_as("SELECT id, name, is_admin, password_hash FROM users WHERE name = ?")
            .bind(c.name.trim())
            .fetch_optional(&s.db)
            .await?;
    let ok = match &row {
        Some((_, _, _, hash)) => auth::check_password(&c.password, hash).await,
        None => {
            // As slow as a real one, so it doesn't tell which names exist.
            auth::check_password(&c.password, crate::safety::nobodys_password()).await;
            false
        }
    };
    match row {
        Some((id, _, _, _)) if ok => {
            crate::safety::right_password(from);
            let user = auth::user_by_id(&s.db, id)
                .await?
                .ok_or(ApiError::NotFound)?;
            crate::safety::second_step(&s, &user, c.code.as_deref()).await?;
            crate::safety::tell_sign_in(&s, &user, c.device.as_deref(), from).await?;
            new_session(&s, user, c.device).await
        }
        _ => {
            crate::safety::wrong_password(&s, from).await;
            crate::activity::log(&s.db, "signin", format!("A sign-in as “{}” failed (wrong name or password).", c.name.trim())).await;
            // Slow down password guessing.
            tokio::time::sleep(std::time::Duration::from_millis(700)).await;
            Err(ApiError::BadRequest("wrong name or password".into()))
        }
    }
}

async fn logout(
    State(s): State<AppState>,
    CurrentUser(_, token): CurrentUser,
) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM sessions WHERE token = ?")
        .bind(token)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn me(CurrentUser(user, _): CurrentUser) -> Json<User> {
    Json(user)
}

async fn list_users(State(s): State<AppState>, _: AdminUser) -> ApiResult<Vec<User>> {
    Ok(Json(
        sqlx::query_as::<_, User>(&format!(
            "SELECT {} FROM users ORDER BY name",
            auth::USER_COLS
        ))
        .fetch_all(&s.db)
        .await?,
    ))
}

#[derive(Deserialize)]
struct NewUser {
    name: String,
    password: String,
    #[serde(default)]
    is_admin: bool,
    #[serde(default = "yes")]
    can_films: bool,
    #[serde(default = "yes")]
    can_shows: bool,
    #[serde(default = "yes")]
    can_livetv: bool,
    #[serde(default)]
    sub_lang: Option<String>,
}

fn yes() -> bool {
    true
}

async fn create_user(
    State(s): State<AppState>,
    _: AdminUser,
    Json(u): Json<NewUser>,
) -> ApiResult<User> {
    check_new_account(&Credentials {
        name: u.name.clone(),
        password: u.password.clone(),
        device: None,
        code: None,
    })?;
    let res = sqlx::query(
        "INSERT INTO users (name, password_hash, is_admin, created_at, can_films, can_shows, can_livetv, sub_lang) VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
    )
    .bind(u.name.trim())
    .bind(auth::hash_password(&u.password)?)
    .bind(u.is_admin)
    .bind(now())
    .bind(u.can_films)
    .bind(u.can_shows)
    .bind(u.can_livetv)
    .bind(match u.sub_lang.as_deref() {
        Some(l) => crate::api_accounts::clean_sub_lang(l)?,
        None => None,
    })
    .execute(&s.db)
    .await;
    match res {
        Ok(r) => Ok(Json(
            auth::user_by_id(&s.db, r.last_insert_rowid())
                .await?
                .ok_or(ApiError::NotFound)?,
        )),
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
            Err(ApiError::BadRequest("that name is taken".into()))
        }
        Err(e) => Err(e.into()),
    }
}

// ---------- films ----------

#[derive(Serialize, sqlx::FromRow)]
pub struct Movie {
    pub id: i64,
    pub title: String,
    pub year: Option<i64>,
    pub overview: Option<String>,
    pub tagline: Option<String>,
    pub runtime_min: Option<i64>,
    pub rating: Option<f64>,
    pub genres: Option<String>,
    #[sqlx(skip)]
    pub poster_url: Option<String>,
    #[sqlx(skip)]
    pub backdrop_url: Option<String>,
    #[serde(skip)]
    pub poster: Option<String>,
    #[serde(skip)]
    pub backdrop: Option<String>,
    pub added_at: String,
    pub size_bytes: i64,
    pub collection_id: Option<i64>,
    pub collection_name: Option<String>,
    /// YouTube key of the trailer.
    pub trailer: Option<String>,
    pub certification: Option<String>,
    #[serde(skip)]
    pub logo: Option<String>,
    /// The title as art (TMDB logo, transparent PNG).
    #[sqlx(skip)]
    pub logo_url: Option<String>,
    /// Its original and Swedish titles, where they differ, for searching.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub other_titles: Option<String>,
    #[sqlx(flatten)]
    #[serde(flatten)]
    pub progress: Progress,
}

#[derive(Serialize, Deserialize, sqlx::FromRow, Default)]
pub struct Progress {
    #[sqlx(default)]
    pub position_secs: Option<f64>,
    #[sqlx(default)]
    pub duration_secs: Option<f64>,
    #[sqlx(default)]
    pub watched: Option<bool>,
}

pub(crate) const MOVIE_SELECT: &str = "SELECT m.id, m.title, m.year, m.overview, m.tagline, m.runtime_min, m.rating, \
    m.genres, m.poster, m.backdrop, m.added_at, m.size_bytes, m.collection_id, m.collection_name, \
    m.trailer, m.certification, m.logo, m.other_titles, p.position_secs, p.duration_secs, p.watched \
    FROM movies m JOIN users u ON u.id = ? \
    LEFT JOIN progress p ON p.movie_id = m.id AND p.user_id = u.id \
    WHERE m.missing = 0 AND m.id NOT IN (SELECT id FROM hidden_movies) \
    AND (u.max_age IS NULL OR (m.age IS NOT NULL AND m.age <= u.max_age))";

pub(crate) fn finish(mut m: Movie) -> Movie {
    m.logo_url = m.logo.as_ref().map(|p| crate::sized::url(&p));
    m.poster_url = m.poster.as_ref().map(|p| crate::sized::url(&p));
    m.backdrop_url = m.backdrop.as_ref().map(|p| crate::sized::url(&p));
    m
}

#[derive(Deserialize)]
struct MovieQuery {
    sort: Option<String>,
    q: Option<String>,
}

async fn list_movies(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Query(q): Query<MovieQuery>,
) -> ApiResult<Vec<Movie>> {
    let order = match q.sort.as_deref() {
        Some("added") => "COALESCE(NULLIF(m.release_date, ''), m.added_at) DESC, m.id DESC",
        Some("year") => "m.year DESC, m.title COLLATE NOCASE",
        Some("rating") => "m.rating DESC",
        _ => "m.title COLLATE NOCASE",
    };
    let mut sql = MOVIE_SELECT.to_string();
    if q.q.is_some() {
        sql.push_str(" AND (m.title LIKE ? OR m.other_titles LIKE ?)");
    }
    sql.push_str(&format!(" ORDER BY {order}"));
    let mut query = sqlx::query_as::<_, Movie>(&sql).bind(user.id);
    if let Some(text) = &q.q {
        let like = format!("%{}%", text.trim());
        query = query.bind(like.clone()).bind(like);
    }
    Ok(Json(
        query
            .fetch_all(&s.db)
            .await?
            .into_iter()
            .map(finish)
            .collect(),
    ))
}

async fn find_movie(s: &AppState, user: &User, id: i64) -> Result<Movie, ApiError> {
    sqlx::query_as::<_, Movie>(&format!("{MOVIE_SELECT} AND m.id = ?"))
        .bind(user.id)
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .map(finish)
        .ok_or(ApiError::NotFound)
}

async fn get_movie(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Movie> {
    Ok(Json(find_movie(&s, &user, id).await?))
}

#[derive(Serialize, sqlx::FromRow)]
pub struct Collection {
    pub id: i64,
    pub name: String,
    #[serde(skip)]
    pub poster: Option<String>,
    #[serde(skip)]
    pub backdrop: Option<String>,
    #[sqlx(skip)]
    pub poster_url: Option<String>,
    #[sqlx(skip)]
    pub backdrop_url: Option<String>,
    pub film_count: i64,
    pub watched_count: i64,
    #[sqlx(skip)]
    pub films: Vec<Movie>,
}

/// Collections that have at least two films this person may see.
async fn collections_for(
    s: &AppState,
    user: &User,
    id: Option<i64>,
) -> Result<Vec<Collection>, ApiError> {
    let sql = format!(
        "SELECT m.collection_id AS id, MAX(m.collection_name) AS name, MAX(m.collection_poster) AS poster, \
         MAX(m.collection_backdrop) AS backdrop, COUNT(*) AS film_count, \
         SUM(COALESCE(p.watched, 0)) AS watched_count \
         FROM ({MOVIE_SELECT} AND m.collection_id IS NOT NULL {}) x \
         JOIN movies m ON m.id = x.id LEFT JOIN progress p ON p.movie_id = m.id AND p.user_id = ? \
         GROUP BY m.collection_id HAVING COUNT(*) >= 2 ORDER BY name COLLATE NOCASE",
        if id.is_some() {
            "AND m.collection_id = ?"
        } else {
            ""
        }
    );
    let mut q = sqlx::query_as::<_, Collection>(&sql).bind(user.id);
    if let Some(id) = id {
        q = q.bind(id);
    }
    let mut list = q.bind(user.id).fetch_all(&s.db).await?;
    for c in &mut list {
        c.poster_url = c.poster.as_ref().map(|p| crate::sized::url(&p));
        c.backdrop_url = c.backdrop.as_ref().map(|p| crate::sized::url(&p));
    }
    Ok(list)
}

async fn list_collections(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
) -> ApiResult<Vec<Collection>> {
    if !user.can_films {
        return Ok(Json(vec![]));
    }
    Ok(Json(collections_for(&s, &user, None).await?))
}

async fn get_collection(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Collection> {
    if !user.can_films {
        return Err(ApiError::NotFound);
    }
    let mut c = collections_for(&s, &user, Some(id))
        .await?
        .pop()
        .ok_or(ApiError::NotFound)?;
    c.films = films_where(
        &s,
        &user,
        "AND m.collection_id = ?",
        "COALESCE(NULLIF(m.release_date, ''), CAST(m.year AS TEXT)), m.title",
        100,
        &[id.to_string()],
    )
    .await?;
    Ok(Json(c))
}

#[derive(Serialize)]
struct Shelf {
    id: String,
    title: String,
    films: Vec<Movie>,
}

#[derive(Serialize)]
struct Home {
    /// Unwatched films for the rotating banner (changes each day).
    spotlight: Vec<Movie>,
    continue_watching: Vec<Movie>,
    recently_added: Vec<Movie>,
    /// Picks made for this user, only the ones that have films in them.
    shelves: Vec<Shelf>,
    film_count: i64,
    /// The next episode of each show you are watching.
    next_up: Vec<crate::api_shows::Episode>,
    new_shows: Vec<crate::api_shows::Show>,
    show_count: i64,
    /// Film series (two or more films), unwatched ones first.
    collections: Vec<Collection>,
}

async fn films_where(
    s: &AppState,
    user: &User,
    filter: &str,
    order: &str,
    limit: i64,
    binds: &[String],
) -> Result<Vec<Movie>, ApiError> {
    let sql = format!("{MOVIE_SELECT} {filter} ORDER BY {order} LIMIT {limit}");
    let mut q = sqlx::query_as::<_, Movie>(&sql).bind(user.id);
    for b in binds {
        q = q.bind(b);
    }
    Ok(q.fetch_all(&s.db).await?.into_iter().map(finish).collect())
}

/// TMDB's kinds of film, and what a row of them is called.
const GENRES: &[(&str, &str)] = &[
    ("Action", "action"),
    ("Adventure", "adventures"),
    ("Animation", "animated films"),
    ("Comedy", "comedies"),
    ("Crime", "crime films"),
    ("Documentary", "documentaries"),
    ("Drama", "dramas"),
    ("Family", "family films"),
    ("Fantasy", "fantasy"),
    ("History", "history"),
    ("Horror", "horror films"),
    ("Music", "music films"),
    ("Mystery", "mysteries"),
    ("Romance", "romance"),
    ("Science Fiction", "science fiction"),
    ("Thriller", "thrillers"),
    ("War", "war films"),
    ("Western", "westerns"),
];

/// The kinds of film somebody has started the most of (at least two) and
/// liked, the favourite first. Thumbs down count against.
pub(crate) async fn favourite_genres(s: &AppState, user: &User) -> Result<Vec<(&'static str, &'static str)>, sqlx::Error> {
    let seen: Vec<(String, i64)> = sqlx::query_as(
        "SELECT m.genres, COALESCE(r.value, 0) FROM progress p JOIN movies m ON m.id = p.movie_id \
         LEFT JOIN ratings r ON r.user_id = p.user_id AND r.kind = 'movie' AND r.item_id = m.id \
         WHERE p.user_id = ? AND m.genres IS NOT NULL AND (p.watched = 1 OR p.position_secs > 0) ORDER BY p.updated_at DESC LIMIT 100",
    )
    .bind(user.id)
    .fetch_all(&s.db)
    .await?;
    let mut points: Vec<(i64, usize)> = GENRES
        .iter()
        .enumerate()
        .map(|(i, (genre, _))| {
            let of: Vec<i64> = seen.iter().filter(|(g, _)| g.split(", ").any(|x| x == *genre)).map(|(_, v)| 1 + 2 * v).collect();
            (if of.len() < 2 { 0 } else { of.iter().sum() }, i)
        })
        .filter(|(n, _)| *n > 0)
        .collect();
    points.sort_by_key(|(n, i)| (-n, *i));
    Ok(points.into_iter().map(|(_, i)| GENRES[i]).collect())
}

const UNWATCHED: &str = "AND COALESCE(p.watched, 0) = 0 AND COALESCE(p.position_secs, 0) = 0";

async fn home(State(s): State<AppState>, CurrentUser(user, _): CurrentUser) -> ApiResult<Home> {
    // A number that changes once a day, so the picks feel fresh but stay put while you browse.
    let day = (time::OffsetDateTime::now_utc().unix_timestamp() / 86_400) % 89 + 7;
    let daily = format!("(m.id * {day}) % 101");

    let continue_watching = films_where(
        &s,
        &user,
        "AND p.position_secs > 0",
        "p.updated_at DESC",
        20,
        &[],
    )
    .await?;
    let recently_added = films_where(
        &s,
        &user,
        "",
        "COALESCE(NULLIF(m.release_date, ''), m.added_at) DESC, m.id DESC",
        20,
        &[],
    )
    .await?;
    let spotlight = films_where(
        &s,
        &user,
        &format!("{UNWATCHED} AND m.backdrop IS NOT NULL"),
        &daily,
        5,
        &[],
    )
    .await?;

    let mut shelves = Vec::new();
    // Films already in one of the rows picked for them.
    let mut had: Vec<i64> = Vec::new();
    let mut from = String::new();
    let mut add = |id: &str, title: String, films: Vec<Movie>| {
        if films.len() >= 2 {
            shelves.push(Shelf {
                id: id.into(),
                title,
                films,
            });
        }
    };

    // Because you watched: the genre of the film you touched last.
    let last: Option<(i64, String, Option<String>)> = sqlx::query_as(
        "SELECT m.id, m.title, m.genres FROM progress p JOIN movies m ON m.id = p.movie_id \
         WHERE p.user_id = ? AND m.missing = 0 AND m.genres IS NOT NULL AND m.genres != '' ORDER BY p.updated_at DESC LIMIT 1",
    )
    .bind(user.id)
    .fetch_optional(&s.db)
    .await?;
    if let Some((last_id, last_title, Some(genres))) = last {
        if let Some(genre) = genres.split(", ").next() {
            let films = films_where(
                &s,
                &user,
                &format!("{UNWATCHED} AND m.id != {last_id} AND m.genres LIKE ?"),
                "m.rating DESC",
                20,
                &[format!("%{genre}%")],
            )
            .await?;
            from = genre.to_string();
            had.extend(films.iter().map(|f| f.id));
            add(
                "because",
                format!("Because you watched {last_title}"),
                films,
            );
        }
    }

    // Because you like: the two kinds of film they watch the most.
    for (i, (genre, title)) in favourite_genres(&s, &user).await?.into_iter().filter(|(g, _)| *g != from).take(2).enumerate() {
        let not = had.iter().map(i64::to_string).collect::<Vec<_>>().join(",");
        let films = films_where(
            &s,
            &user,
            &format!("{UNWATCHED} AND m.id NOT IN ({not}) AND m.genres LIKE ?"),
            // The good ones first, another mix each day.
            &format!("(m.rating >= 6.5) DESC, {daily}"),
            20,
            &[format!("%{genre}%")],
        )
        .await?;
        had.extend(films.iter().map(|f| f.id));
        add(["like1", "like2"][i], format!("Because you like {title}"), films);
    }

    let short = films_where(
        &s,
        &user,
        &format!("{UNWATCHED} AND m.runtime_min > 0 AND m.runtime_min <= 100"),
        "m.rating DESC",
        20,
        &[],
    )
    .await?;
    add("tonight", "For a short evening".into(), short);

    let rated = films_where(
        &s,
        &user,
        &format!("{UNWATCHED} AND m.rating >= 7.5"),
        "m.rating DESC",
        20,
        &[],
    )
    .await?;
    add("rated", "Highly rated, not seen yet".into(), rated);

    // A decade from the library, picked by the day.
    let decades: Vec<(i64,)> = sqlx::query_as(
        "SELECT (year / 10) * 10 AS d FROM movies WHERE missing = 0 AND id NOT IN (SELECT id FROM hidden_movies) AND year IS NOT NULL GROUP BY d HAVING COUNT(*) >= 2 ORDER BY d",
    )
    .fetch_all(&s.db)
    .await?;
    if !decades.is_empty() {
        let (d,) = decades[(day as usize) % decades.len()];
        let films = films_where(
            &s,
            &user,
            &format!("AND m.year >= {d} AND m.year < {}", d + 10),
            &daily,
            20,
            &[],
        )
        .await?;
        add(
            "decade",
            format!(
                "From the {}s",
                if d >= 2000 {
                    d.to_string()
                } else {
                    format!("'{}", d % 100)
                }
            ),
            films,
        );
    }

    let (film_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM movies WHERE missing = 0 AND id NOT IN (SELECT id FROM hidden_movies)")
        .fetch_one(&s.db)
        .await?;
    let (show_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM shows WHERE missing = 0 AND id NOT IN (SELECT id FROM hidden_shows)")
        .fetch_one(&s.db)
        .await?;

    let watching: Vec<(i64,)> = sqlx::query_as(
        "SELECT e.show_id FROM episode_progress p JOIN episodes e ON e.id = p.episode_id \
         WHERE p.user_id = ? AND e.missing = 0 GROUP BY e.show_id ORDER BY MAX(p.updated_at) DESC LIMIT 60",
    )
    .bind(user.id)
    .fetch_all(&s.db)
    .await?;
    let mut next_up = Vec::new();
    for (show_id,) in watching {
        // (Shows seen to the end have no next one, so they don't fill it up.)
        if next_up.len() >= 12 {
            break;
        }
        if let Some(e) = crate::api_shows::next_up_for(&s, &user, show_id).await? {
            next_up.push(e);
        }
    }
    let new_shows =
        crate::api_shows::shows_where(&s, &user, "", crate::api_shows::NEWEST_EPISODE, 20).await?;
    let mut collections = collections_for(&s, &user, None).await?;
    collections.sort_by_key(|c| (c.watched_count >= c.film_count, (c.id * day) % 101));
    collections.truncate(20);
    // Only what this person may use.
    let films = user.can_films;
    let shows = user.can_shows;
    if films {
        crate::keyframes::warm(&s, "movies", continue_watching.iter().take(6).map(|m| m.id).collect());
    }
    if shows {
        crate::keyframes::warm(&s, "episodes", next_up.iter().take(6).map(|e| e.id).collect());
    }
    Ok(Json(Home {
        spotlight: if films { spotlight } else { vec![] },
        continue_watching: if films { continue_watching } else { vec![] },
        recently_added: if films { recently_added } else { vec![] },
        shelves: if films { shelves } else { vec![] },
        film_count: if films { film_count } else { 0 },
        next_up: if shows { next_up } else { vec![] },
        new_shows: if shows { new_shows } else { vec![] },
        show_count: if shows { show_count } else { 0 },
        collections: if films { collections } else { vec![] },
    }))
}

pub(crate) async fn movie_path(s: &AppState, id: i64) -> Result<String, ApiError> {
    let (path,): (String,) = sqlx::query_as("SELECT path FROM movies WHERE id = ? AND missing = 0")
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    Ok(path)
}

/// Sends the file as it is (direct play, with seeking).
async fn stream_movie(
    State(s): State<AppState>,
    _: CurrentUser,
    Path(id): Path<i64>,
    req: Request,
) -> Result<Response, ApiError> {
    crate::media::direct(movie_path(&s, id).await?, req).await
}

/// Converted on the fly, for devices that can't play AV1 or slow links.
async fn convert_movie(
    State(s): State<AppState>,
    CurrentUser(who, _): CurrentUser,
    Path(id): Path<i64>,
    Query(q): Query<crate::media::ConvertQuery>,
) -> Result<Response, ApiError> {
    crate::media::convert(&s.config, movie_path(&s, id).await?, q, &who).await
}

async fn movie_audio(
    State(s): State<AppState>,
    _: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<Vec<crate::media::AudioStream>> {
    Ok(Json(
        crate::media::audio_streams(&movie_path(&s, id).await?).await?,
    ))
}

async fn movie_subs(
    State(s): State<AppState>,
    _: CurrentUser,
    Path(id): Path<i64>,
    axum::extract::Query(q): axum::extract::Query<crate::media::ListQuery>,
) -> ApiResult<Vec<crate::subtitles::Subtitle>> {
    Ok(Json(
        crate::media::subtitle_list_with(&movie_path(&s, id).await?, q.pictures.unwrap_or(false)).await,
    ))
}

async fn movie_sub_file(
    State(s): State<AppState>,
    _: CurrentUser,
    Path((id, index)): Path<(i64, usize)>,
    axum::extract::Query(q): axum::extract::Query<crate::media::SubQuery>,
) -> Result<Response, ApiError> {
    crate::media::subtitle_file(&s.config, &movie_path(&s, id).await?, index, q).await
}

async fn movie_picture_sub(
    State(s): State<AppState>,
    _: CurrentUser,
    Path((id, stream)): Path<(i64, usize)>,
) -> Result<Response, ApiError> {
    crate::media::picture_subtitle(&s.config, &movie_path(&s, id).await?, stream).await
}

#[derive(Deserialize)]
struct ProgressUpdate {
    position_secs: f64,
    duration_secs: Option<f64>,
    /// How long ago this was, for something watched while the server
    /// couldn't be reached. Never overrules what was saved since.
    ago_secs: Option<i64>,
}

/// When that was, as [now] writes it (never in the future).
pub fn time_ago(secs: i64) -> String {
    let at = time::OffsetDateTime::now_utc() - time::Duration::seconds(secs.clamp(0, 366 * 24 * 3600));
    at.format(&time::format_description::well_known::Rfc3339).unwrap_or_default()
}

async fn save_progress(
    State(s): State<AppState>,
    CurrentUser(user, _): CurrentUser,
    Path(id): Path<i64>,
    Json(p): Json<ProgressUpdate>,
) -> Result<StatusCode, ApiError> {
    find_movie(&s, &user, id).await?;
    if p.ago_secs.is_none() {
        crate::media::mark_play();
        let secs = crate::api_admin::note_playing(&user, "movie", id, p.position_secs, p.duration_secs);
        crate::activity::add_watch(&s.db, user.id, "movie", id, secs).await;
    }
    // Past 90% counts as watched, and the film leaves Continue watching.
    let watched = p
        .duration_secs
        .is_some_and(|d| d > 0.0 && p.position_secs / d >= 0.9);
    sqlx::query(
        "INSERT INTO progress (user_id, movie_id, position_secs, duration_secs, watched, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?) ON CONFLICT(user_id, movie_id) DO UPDATE SET \
         position_secs = excluded.position_secs, duration_secs = COALESCE(excluded.duration_secs, duration_secs), \
         watched = MAX(watched, excluded.watched), updated_at = excluded.updated_at \
         WHERE ? OR julianday(updated_at) < julianday(excluded.updated_at)",
    )
    .bind(user.id)
    .bind(id)
    .bind(if watched { 0.0 } else { p.position_secs.max(0.0) })
    .bind(p.duration_secs)
    .bind(watched)
    .bind(p.ago_secs.map_or_else(now, time_ago))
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
    find_movie(&s, &user, id).await?;
    sqlx::query(
        "INSERT INTO progress (user_id, movie_id, position_secs, watched, updated_at) VALUES (?, ?, 0, ?, ?) \
         ON CONFLICT(user_id, movie_id) DO UPDATE SET position_secs = 0, watched = excluded.watched, updated_at = excluded.updated_at \
         WHERE ? OR julianday(updated_at) < julianday(excluded.updated_at)",
    )
    .bind(user.id)
    .bind(id)
    .bind(w.watched)
    .bind(w.ago_secs.map_or_else(now, time_ago))
    .bind(w.ago_secs.is_none())
    .execute(&s.db)
    .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- library ----------

async fn start_scan(State(s): State<AppState>, _: AdminUser) -> StatusCode {
    tokio::spawn(async move {
        if let Err(e) = scanner::scan(&s).await {
            tracing::error!("library scan failed: {e:#}");
        }
    });
    StatusCode::ACCEPTED
}

#[derive(Serialize)]
struct ScanStatus {
    scanning: bool,
    last_scan_at: Option<String>,
    last_report: Option<scanner::ScanReport>,
    movie_count: i64,
}

async fn scan_status(State(s): State<AppState>, _: CurrentUser) -> ApiResult<ScanStatus> {
    let scanning = s.scan_lock.try_lock().is_err();
    let last = s.last_scan.lock().await.clone();
    let (movie_count,): (i64,) = sqlx::query_as("SELECT COUNT(*) FROM movies WHERE missing = 0")
        .fetch_one(&s.db)
        .await?;
    Ok(Json(ScanStatus {
        scanning,
        last_scan_at: last.as_ref().map(|l| l.0.clone()),
        last_report: last.map(|l| l.1),
        movie_count,
    }))
}

/// Conversions running now: all of them for the Admin, else your own.
async fn streams(CurrentUser(who, _): CurrentUser) -> Json<Vec<crate::media::LiveStream>> {
    Json(
        crate::media::live_streams()
            .into_iter()
            .filter(|x| who.is_admin || x.user_id == who.id)
            .collect(),
    )
}

async fn movie_video(
    State(s): State<AppState>,
    _: CurrentUser,
    Path(id): Path<i64>,
) -> ApiResult<crate::media::VideoInfo> {
    Ok(Json(crate::media::video_info(&movie_path(&s, id).await?).await))
}
