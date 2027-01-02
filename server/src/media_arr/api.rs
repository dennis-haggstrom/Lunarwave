//! Admin HTTP API for Lunarwave's built-in Radarr (films) and Sonarr (shows).

use axum::extract::{Path, Query, State};
use axum::http::StatusCode;
use axum::routing::{delete, get, post, put};
use axum::{Json, Router};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use super::client::{self, DownloadClient};
use super::indexer::{self, Indexer};
use super::parser::ALL_QUALITIES;
use super::scorer::{PreferredWord, QualityProfile};
use super::{ArrSettings, ManualGrabInput};
use crate::auth::AdminUser;
use crate::error::ApiError;
use crate::{AppState, now};

type ApiResult<T> = Result<Json<T>, ApiError>;

pub fn routes() -> Router<AppState> {
    Router::new()
        .route("/api/admin/arr-native/settings", get(get_settings).put(put_settings))
        .route("/api/admin/arr-native/indexers", get(list_indexers).post(add_indexer))
        .route("/api/admin/arr-native/indexers/{id}", put(save_indexer).delete(delete_indexer))
        .route("/api/admin/arr-native/indexers/test", post(test_indexer))
        .route("/api/admin/arr-native/clients", get(list_clients).post(add_client))
        .route("/api/admin/arr-native/clients/{id}", put(save_client).delete(delete_client))
        .route("/api/admin/arr-native/clients/test", post(test_client))
        .route("/api/admin/arr-native/profiles", get(list_profiles).post(add_profile))
        .route("/api/admin/arr-native/profiles/{id}", put(save_profile).delete(delete_profile))
        .route("/api/admin/arr-native/lookup", get(lookup))
        .route("/api/admin/arr-native/movies", get(list_movies).post(add_movie))
        .route("/api/admin/arr-native/movies/{id}", put(update_movie).delete(delete_movie))
        .route("/api/admin/arr-native/movies/{id}/search", post(search_movie))
        .route("/api/admin/arr-native/movies/{id}/releases", get(movie_releases))
        .route("/api/admin/arr-native/shows", get(list_shows).post(add_show))
        .route("/api/admin/arr-native/shows/{id}", get(get_show).put(update_show).delete(delete_show))
        .route("/api/admin/arr-native/shows/{id}/search", post(search_show))
        .route("/api/admin/arr-native/shows/{id}/refresh", post(refresh_show))
        .route("/api/admin/arr-native/shows/{id}/seasons/{season}", put(toggle_season))
        .route("/api/admin/arr-native/shows/{id}/episodes/{ep_id}", put(toggle_episode))
        .route("/api/admin/arr-native/shows/{id}/releases", get(show_releases))
        .route("/api/admin/arr-native/grab", post(manual_grab))
        .route("/api/admin/arr-native/queue", get(list_queue))
        .route("/api/admin/arr-native/queue/refresh", post(refresh_queue))
        .route("/api/admin/arr-native/queue/{id}/import", post(import_queue_item))
        .route("/api/admin/arr-native/queue/{id}", delete(delete_queue_item))
        .route("/api/admin/arr-native/history", get(list_history))
        .route("/api/admin/arr-native/blocklist", get(list_blocklist))
        .route("/api/admin/arr-native/blocklist/{id}", delete(delete_blocklist))
        .route("/api/admin/arr-native/exclusions", get(list_exclusions))
        .route("/api/admin/arr-native/exclusions/{id}", delete(delete_exclusion))
        .route("/api/admin/arr-native/sync/library", post(sync_library))
        .route("/api/admin/arr-native/sync/rss", post(sync_rss))
        .route("/api/admin/arr-native/search-missing", post(search_missing))
}

fn image_url(path: &Option<String>, size: &str) -> Option<String> {
    let p = path.as_deref()?;
    if p.starts_with('/') {
        let name = format!("{size}/{}", p.trim_start_matches('/'));
        return Some(format!("/api/tmdb/image/{}/{name}", crate::sized::seal(&name)));
    }
    Some(crate::sized::url(p))
}

// ---------- Settings ----------

#[derive(Serialize)]
struct SettingsResponse {
    #[serde(flatten)]
    settings: ArrSettings,
    all_qualities: &'static [&'static str],
    external_radarr: bool,
    external_sonarr: bool,
}

async fn get_settings(State(s): State<AppState>, _: AdminUser) -> ApiResult<SettingsResponse> {
    let settings = super::get_settings(&s).await.map_err(ApiError::Other)?;
    Ok(Json(SettingsResponse {
        settings,
        all_qualities: ALL_QUALITIES,
        external_radarr: s.radarr.is_some(),
        external_sonarr: s.sonarr.is_some(),
    }))
}

async fn put_settings(
    State(s): State<AppState>,
    _: AdminUser,
    Json(cfg): Json<ArrSettings>,
) -> ApiResult<ArrSettings> {
    super::save_settings(&s.db, &cfg).await.map_err(ApiError::Other)?;
    Ok(Json(super::get_settings(&s).await.map_err(ApiError::Other)?))
}

// ---------- Indexers ----------

#[derive(Serialize)]
struct IndexerView {
    #[serde(flatten)]
    indexer: Indexer,
    has_api_key: bool,
}

#[derive(Deserialize)]
struct IndexerForm {
    name: String,
    kind: String,
    url: String,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default = "def_movie_cats")]
    categories_movies: String,
    #[serde(default = "def_show_cats")]
    categories_shows: String,
    #[serde(default = "yes")]
    enable_movies: bool,
    #[serde(default = "yes")]
    enable_shows: bool,
    #[serde(default = "yes")]
    enable_rss: bool,
    #[serde(default = "yes")]
    enable_search: bool,
    #[serde(default = "def_priority")]
    priority: i64,
    #[serde(default = "one")]
    min_seeders: i64,
    #[serde(default = "yes")]
    enabled: bool,
}

fn def_movie_cats() -> String {
    "2000,2010,2020,2030,2040,2045,2050,2060".into()
}
fn def_show_cats() -> String {
    "5000,5010,5020,5030,5040,5045,5050,5070".into()
}
fn yes() -> bool {
    true
}
fn def_priority() -> i64 {
    25
}
fn one() -> i64 {
    1
}

fn validate_url(url: &str) -> Result<String, ApiError> {
    let u = url.trim().trim_end_matches('/').to_string();
    if !(u.starts_with("http://") || u.starts_with("https://")) {
        return Err(ApiError::BadRequest("the address must start with http:// or https://".into()));
    }
    let after_scheme = u.split_once("://").map(|x| x.1).unwrap_or("");
    let authority = after_scheme.split('/').next().unwrap_or("");
    if authority.contains('@') || u.contains('?') {
        return Err(ApiError::BadRequest(
            "put usernames, passwords and API keys in their own fields, not in the address".into(),
        ));
    }
    Ok(u)
}

async fn list_indexers(State(s): State<AppState>, _: AdminUser) -> ApiResult<Vec<IndexerView>> {
    let rows: Vec<Indexer> =
        sqlx::query_as("SELECT * FROM arr_indexers ORDER BY priority ASC, name COLLATE NOCASE")
            .fetch_all(&s.db)
            .await?;
    Ok(Json(
        rows.into_iter()
            .map(|indexer| {
                let has_api_key = !indexer.api_key.is_empty();
                IndexerView { indexer, has_api_key }
            })
            .collect(),
    ))
}

async fn add_indexer(
    State(s): State<AppState>,
    _: AdminUser,
    Json(f): Json<IndexerForm>,
) -> ApiResult<IndexerView> {
    if f.name.trim().is_empty() {
        return Err(ApiError::BadRequest("a name is needed".into()));
    }
    if !matches!(f.kind.as_str(), "newznab" | "torznab") {
        return Err(ApiError::BadRequest("kind must be newznab or torznab".into()));
    }
    let url = validate_url(&f.url)?;
    let t = now();
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO arr_indexers \
         (name, kind, url, api_key, categories_movies, categories_shows, enable_movies, enable_shows, enable_rss, enable_search, priority, min_seeders, enabled, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(f.name.trim())
    .bind(&f.kind)
    .bind(&url)
    .bind(f.api_key.as_deref().unwrap_or("").trim())
    .bind(f.categories_movies.trim())
    .bind(f.categories_shows.trim())
    .bind(f.enable_movies)
    .bind(f.enable_shows)
    .bind(f.enable_rss)
    .bind(f.enable_search)
    .bind(f.priority.clamp(1, 100))
    .bind(f.min_seeders.max(0))
    .bind(f.enabled)
    .bind(&t)
    .bind(&t)
    .fetch_one(&s.db)
    .await?;
    let idx: Indexer = sqlx::query_as("SELECT * FROM arr_indexers WHERE id = ?")
        .bind(id)
        .fetch_one(&s.db)
        .await?;
    let has_api_key = !idx.api_key.is_empty();
    Ok(Json(IndexerView { indexer: idx, has_api_key }))
}

async fn save_indexer(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
    Json(f): Json<IndexerForm>,
) -> ApiResult<IndexerView> {
    if f.name.trim().is_empty() {
        return Err(ApiError::BadRequest("a name is needed".into()));
    }
    if !matches!(f.kind.as_str(), "newznab" | "torznab") {
        return Err(ApiError::BadRequest("kind must be newznab or torznab".into()));
    }
    let url = validate_url(&f.url)?;
    let existing: Indexer = sqlx::query_as("SELECT * FROM arr_indexers WHERE id = ?")
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    let key = match f.api_key.as_deref().map(str::trim) {
        Some(k) if !k.is_empty() => k.to_string(),
        _ => existing.api_key,
    };
    sqlx::query(
        "UPDATE arr_indexers SET name = ?, kind = ?, url = ?, api_key = ?, categories_movies = ?, categories_shows = ?, \
         enable_movies = ?, enable_shows = ?, enable_rss = ?, enable_search = ?, priority = ?, min_seeders = ?, enabled = ?, updated_at = ? WHERE id = ?",
    )
    .bind(f.name.trim())
    .bind(&f.kind)
    .bind(&url)
    .bind(&key)
    .bind(f.categories_movies.trim())
    .bind(f.categories_shows.trim())
    .bind(f.enable_movies)
    .bind(f.enable_shows)
    .bind(f.enable_rss)
    .bind(f.enable_search)
    .bind(f.priority.clamp(1, 100))
    .bind(f.min_seeders.max(0))
    .bind(f.enabled)
    .bind(now())
    .bind(id)
    .execute(&s.db)
    .await?;
    let idx: Indexer = sqlx::query_as("SELECT * FROM arr_indexers WHERE id = ?")
        .bind(id)
        .fetch_one(&s.db)
        .await?;
    let has_api_key = !idx.api_key.is_empty();
    Ok(Json(IndexerView { indexer: idx, has_api_key }))
}

async fn delete_indexer(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM arr_indexers WHERE id = ?")
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct TestIndexerReq {
    id: Option<i64>,
    url: String,
    #[serde(default)]
    api_key: Option<String>,
}

async fn test_indexer(
    State(s): State<AppState>,
    _: AdminUser,
    Json(req): Json<TestIndexerReq>,
) -> ApiResult<Value> {
    let url = validate_url(&req.url)?;
    let key = match (req.api_key.as_deref().map(str::trim), req.id) {
        (Some(k), _) if !k.is_empty() => k.to_string(),
        (_, Some(id)) => sqlx::query_scalar::<_, String>("SELECT api_key FROM arr_indexers WHERE id = ?")
            .bind(id)
            .fetch_optional(&s.db)
            .await?
            .unwrap_or_default(),
        _ => String::new(),
    };
    match indexer::test_indexer(&url, &key).await {
        Ok(label) => Ok(Json(json!({ "ok": true, "label": label }))),
        Err(e) => Err(ApiError::BadRequest(format!("indexer did not answer: {}", indexer::redact(&format!("{e:#}"), &key)))),
    }
}

// ---------- Download clients ----------

#[derive(Serialize)]
struct ClientView {
    #[serde(flatten)]
    client: DownloadClient,
    has_api_key: bool,
    has_password: bool,
}

#[derive(Deserialize)]
struct ClientForm {
    name: String,
    kind: String,
    url: String,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: Option<String>,
    #[serde(default = "def_cat_movies")]
    category_movies: String,
    #[serde(default = "def_cat_shows")]
    category_shows: String,
    #[serde(default)]
    remote_path: String,
    #[serde(default)]
    local_path: String,
    #[serde(default = "one")]
    priority: i64,
    #[serde(default = "yes")]
    remove_completed: bool,
    #[serde(default = "yes")]
    enabled: bool,
}

fn def_cat_movies() -> String {
    "movies".into()
}
fn def_cat_shows() -> String {
    "tv".into()
}

async fn list_clients(State(s): State<AppState>, _: AdminUser) -> ApiResult<Vec<ClientView>> {
    let rows: Vec<DownloadClient> =
        sqlx::query_as("SELECT * FROM arr_clients ORDER BY priority ASC, name COLLATE NOCASE")
            .fetch_all(&s.db)
            .await?;
    Ok(Json(
        rows.into_iter()
            .map(|c| {
                let has_api_key = !c.api_key.is_empty();
                let has_password = !c.password.is_empty();
                ClientView { client: c, has_api_key, has_password }
            })
            .collect(),
    ))
}

async fn add_client(
    State(s): State<AppState>,
    _: AdminUser,
    Json(f): Json<ClientForm>,
) -> ApiResult<ClientView> {
    if f.name.trim().is_empty() {
        return Err(ApiError::BadRequest("a name is needed".into()));
    }
    if !matches!(f.kind.as_str(), "sabnzbd" | "nzbget" | "qbittorrent" | "transmission") {
        return Err(ApiError::BadRequest("kind must be sabnzbd, nzbget, qbittorrent or transmission".into()));
    }
    let url = validate_url(&f.url)?;
    let t = now();
    let (id,): (i64,) = sqlx::query_as(
        "INSERT INTO arr_clients \
         (name, kind, url, api_key, username, password, category_movies, category_shows, remote_path, local_path, priority, remove_completed, enabled, created_at, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(f.name.trim())
    .bind(&f.kind)
    .bind(&url)
    .bind(f.api_key.as_deref().unwrap_or("").trim())
    .bind(f.username.trim())
    .bind(f.password.as_deref().unwrap_or(""))
    .bind(f.category_movies.trim())
    .bind(f.category_shows.trim())
    .bind(f.remote_path.trim())
    .bind(f.local_path.trim())
    .bind(f.priority.clamp(1, 100))
    .bind(f.remove_completed)
    .bind(f.enabled)
    .bind(&t)
    .bind(&t)
    .fetch_one(&s.db)
    .await?;
    let c: DownloadClient = sqlx::query_as("SELECT * FROM arr_clients WHERE id = ?")
        .bind(id)
        .fetch_one(&s.db)
        .await?;
    let (has_api_key, has_password) = (!c.api_key.is_empty(), !c.password.is_empty());
    Ok(Json(ClientView { client: c, has_api_key, has_password }))
}

async fn save_client(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
    Json(f): Json<ClientForm>,
) -> ApiResult<ClientView> {
    if f.name.trim().is_empty() {
        return Err(ApiError::BadRequest("a name is needed".into()));
    }
    if !matches!(f.kind.as_str(), "sabnzbd" | "nzbget" | "qbittorrent" | "transmission") {
        return Err(ApiError::BadRequest("kind must be sabnzbd, nzbget, qbittorrent or transmission".into()));
    }
    let url = validate_url(&f.url)?;
    let existing: DownloadClient = sqlx::query_as("SELECT * FROM arr_clients WHERE id = ?")
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    let api_key = match f.api_key.as_deref().map(str::trim) {
        Some(k) if !k.is_empty() => k.to_string(),
        _ => existing.api_key,
    };
    let password = match f.password.as_deref() {
        Some(p) if !p.is_empty() => p.to_string(),
        _ => existing.password,
    };
    sqlx::query(
        "UPDATE arr_clients SET name = ?, kind = ?, url = ?, api_key = ?, username = ?, password = ?, \
         category_movies = ?, category_shows = ?, remote_path = ?, local_path = ?, priority = ?, remove_completed = ?, enabled = ?, updated_at = ? WHERE id = ?",
    )
    .bind(f.name.trim())
    .bind(&f.kind)
    .bind(&url)
    .bind(&api_key)
    .bind(f.username.trim())
    .bind(&password)
    .bind(f.category_movies.trim())
    .bind(f.category_shows.trim())
    .bind(f.remote_path.trim())
    .bind(f.local_path.trim())
    .bind(f.priority.clamp(1, 100))
    .bind(f.remove_completed)
    .bind(f.enabled)
    .bind(now())
    .bind(id)
    .execute(&s.db)
    .await?;
    let c: DownloadClient = sqlx::query_as("SELECT * FROM arr_clients WHERE id = ?")
        .bind(id)
        .fetch_one(&s.db)
        .await?;
    let (has_api_key, has_password) = (!c.api_key.is_empty(), !c.password.is_empty());
    Ok(Json(ClientView { client: c, has_api_key, has_password }))
}

async fn delete_client(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM arr_clients WHERE id = ?")
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct TestClientReq {
    id: Option<i64>,
    kind: String,
    url: String,
    #[serde(default)]
    api_key: Option<String>,
    #[serde(default)]
    username: String,
    #[serde(default)]
    password: Option<String>,
}

async fn test_client(
    State(s): State<AppState>,
    _: AdminUser,
    Json(req): Json<TestClientReq>,
) -> ApiResult<Value> {
    let url = validate_url(&req.url)?;
    let existing: Option<DownloadClient> = match req.id {
        Some(id) => sqlx::query_as("SELECT * FROM arr_clients WHERE id = ?")
            .bind(id)
            .fetch_optional(&s.db)
            .await?,
        None => None,
    };
    let api_key = req
        .api_key
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| existing.as_ref().map(|e| e.api_key.clone()))
        .unwrap_or_default();
    let password = req
        .password
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .or_else(|| existing.as_ref().map(|e| e.password.clone()))
        .unwrap_or_default();
    let probe = DownloadClient {
        id: 0,
        name: "test".into(),
        kind: req.kind,
        url,
        api_key,
        username: req.username,
        password,
        category_movies: String::new(),
        category_shows: String::new(),
        remote_path: String::new(),
        local_path: String::new(),
        priority: 1,
        remove_completed: true,
        enabled: true,
        last_error: None,
        created_at: String::new(),
        updated_at: String::new(),
    };
    match client::test_client(&probe).await {
        Ok(label) => Ok(Json(json!({ "ok": true, "label": label }))),
        Err(e) => Err(ApiError::BadRequest(format!(
            "download client did not answer: {}",
            indexer::scrub_secrets(&format!("{e:#}"), &[probe.api_key.trim(), probe.password.as_str()])
        ))),
    }
}

// ---------- Quality profiles ----------

#[derive(Deserialize)]
struct ProfileForm {
    name: String,
    allowed_qualities: Vec<String>,
    cutoff_quality: String,
    #[serde(default = "yes")]
    upgrade_allowed: bool,
    #[serde(default)]
    min_score: i32,
    #[serde(default)]
    cutoff_score: i32,
    #[serde(default)]
    preferred_words: Vec<PreferredWord>,
    #[serde(default)]
    blocked_words: Vec<String>,
    #[serde(default)]
    min_size_mb_per_min: f64,
    #[serde(default)]
    max_size_mb_per_min: f64,
    #[serde(default)]
    is_default: bool,
}

async fn list_profiles(State(s): State<AppState>, _: AdminUser) -> ApiResult<Vec<QualityProfile>> {
    Ok(Json(super::load_profiles(&s.db).await.map_err(ApiError::Other)?))
}

async fn add_profile(
    State(s): State<AppState>,
    _: AdminUser,
    Json(f): Json<ProfileForm>,
) -> ApiResult<QualityProfile> {
    if f.name.trim().is_empty() {
        return Err(ApiError::BadRequest("a name is needed".into()));
    }
    if f.allowed_qualities.is_empty() {
        return Err(ApiError::BadRequest("pick at least one quality".into()));
    }
    if f.is_default {
        sqlx::query("UPDATE arr_quality_profiles SET is_default = 0")
            .execute(&s.db)
            .await?;
    }
    let res = sqlx::query_as::<_, (i64,)>(
        "INSERT INTO arr_quality_profiles \
         (name, allowed_qualities, cutoff_quality, upgrade_allowed, min_score, cutoff_score, preferred_words, blocked_words, min_size_mb_per_min, max_size_mb_per_min, is_default, updated_at) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?) RETURNING id",
    )
    .bind(f.name.trim())
    .bind(serde_json::to_string(&f.allowed_qualities).unwrap_or_else(|_| "[]".into()))
    .bind(f.cutoff_quality.trim())
    .bind(f.upgrade_allowed)
    .bind(f.min_score)
    .bind(f.cutoff_score)
    .bind(serde_json::to_string(&f.preferred_words).unwrap_or_else(|_| "[]".into()))
    .bind(serde_json::to_string(&f.blocked_words).unwrap_or_else(|_| "[]".into()))
    .bind(f.min_size_mb_per_min.max(0.0))
    .bind(f.max_size_mb_per_min.max(0.0))
    .bind(f.is_default)
    .bind(now())
    .fetch_one(&s.db)
    .await;
    let (id,) = match res {
        Ok(r) => r,
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
            return Err(ApiError::BadRequest("that name is taken".into()));
        }
        Err(e) => return Err(e.into()),
    };
    Ok(Json(super::profile_by_id(&s.db, Some(id)).await.map_err(ApiError::Other)?))
}

async fn save_profile(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
    Json(f): Json<ProfileForm>,
) -> ApiResult<QualityProfile> {
    if f.name.trim().is_empty() {
        return Err(ApiError::BadRequest("a name is needed".into()));
    }
    if f.allowed_qualities.is_empty() {
        return Err(ApiError::BadRequest("pick at least one quality".into()));
    }
    if f.is_default {
        sqlx::query("UPDATE arr_quality_profiles SET is_default = 0")
            .execute(&s.db)
            .await?;
    }
    let res = sqlx::query(
        "UPDATE arr_quality_profiles SET name = ?, allowed_qualities = ?, cutoff_quality = ?, upgrade_allowed = ?, \
         min_score = ?, cutoff_score = ?, preferred_words = ?, blocked_words = ?, min_size_mb_per_min = ?, max_size_mb_per_min = ?, is_default = ?, updated_at = ? WHERE id = ?",
    )
    .bind(f.name.trim())
    .bind(serde_json::to_string(&f.allowed_qualities).unwrap_or_else(|_| "[]".into()))
    .bind(f.cutoff_quality.trim())
    .bind(f.upgrade_allowed)
    .bind(f.min_score)
    .bind(f.cutoff_score)
    .bind(serde_json::to_string(&f.preferred_words).unwrap_or_else(|_| "[]".into()))
    .bind(serde_json::to_string(&f.blocked_words).unwrap_or_else(|_| "[]".into()))
    .bind(f.min_size_mb_per_min.max(0.0))
    .bind(f.max_size_mb_per_min.max(0.0))
    .bind(f.is_default)
    .bind(now())
    .bind(id)
    .execute(&s.db)
    .await;
    match res {
        Ok(r) if r.rows_affected() == 0 => return Err(ApiError::NotFound),
        Ok(_) => {}
        Err(sqlx::Error::Database(e)) if e.is_unique_violation() => {
            return Err(ApiError::BadRequest("that name is taken".into()));
        }
        Err(e) => return Err(e.into()),
    }
    Ok(Json(super::profile_by_id(&s.db, Some(id)).await.map_err(ApiError::Other)?))
}

async fn delete_profile(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let count: i64 = sqlx::query_scalar("SELECT COUNT(*) FROM arr_quality_profiles")
        .fetch_one(&s.db)
        .await?;
    if count <= 1 {
        return Err(ApiError::BadRequest("at least one quality profile must remain".into()));
    }
    sqlx::query("DELETE FROM arr_quality_profiles WHERE id = ?")
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

// ---------- TMDB Lookup ----------

#[derive(Deserialize)]
struct LookupQuery {
    q: String,
    kind: Option<String>,
}

#[derive(Serialize)]
struct LookupItem {
    kind: &'static str,
    tmdb_id: i64,
    title: String,
    year: Option<i32>,
    overview: Option<String>,
    poster_url: Option<String>,
    already_added: bool,
}

async fn lookup(
    State(s): State<AppState>,
    _: AdminUser,
    Query(q): Query<LookupQuery>,
) -> ApiResult<Vec<LookupItem>> {
    let words = q.q.trim();
    if words.is_empty() {
        return Ok(Json(Vec::new()));
    }
    let tmdb = s
        .tmdb
        .as_ref()
        .ok_or_else(|| ApiError::BadRequest("search needs a TMDB key on the server".into()))?;
    let found = tmdb.search(words).await.map_err(ApiError::Other)?;
    let filter_kind = q.kind.as_deref();
    let mut out = Vec::new();
    for f in found {
        if let Some(k) = filter_kind {
            if f.kind != k {
                continue;
            }
        }
        let table = if f.kind == "movie" { "arr_movies" } else { "arr_shows" };
        let added: bool = sqlx::query_scalar(&format!("SELECT EXISTS (SELECT 1 FROM {table} WHERE tmdb_id = ?)"))
            .bind(f.tmdb_id)
            .fetch_one(&s.db)
            .await?;
        out.push(LookupItem {
            kind: f.kind,
            tmdb_id: f.tmdb_id,
            title: f.title,
            year: f.year,
            overview: f.overview,
            poster_url: image_url(&f.poster_path, "w342"),
            already_added: added,
        });
    }
    Ok(Json(out))
}

// ---------- Monitored Movies ----------

#[derive(Serialize, sqlx::FromRow)]
struct MovieRow {
    id: i64,
    tmdb_id: i64,
    imdb_id: Option<String>,
    title: String,
    year: Option<i64>,
    overview: Option<String>,
    #[serde(skip)]
    poster_path: Option<String>,
    #[sqlx(skip)]
    poster_url: Option<String>,
    release_date: Option<String>,
    cinema_date: Option<String>,
    digital_date: Option<String>,
    runtime_min: Option<i64>,
    monitored: bool,
    quality_profile_id: Option<i64>,
    profile_name: Option<String>,
    root_folder: String,
    minimum_availability: String,
    status: String,
    has_file: bool,
    file_path: Option<String>,
    current_quality: Option<String>,
    current_score: i32,
    size_bytes: i64,
    added_at: String,
    last_searched_at: Option<String>,
}

async fn list_movies(State(s): State<AppState>, _: AdminUser) -> ApiResult<Vec<MovieRow>> {
    let mut rows: Vec<MovieRow> = sqlx::query_as(
        "SELECT m.id, m.tmdb_id, m.imdb_id, m.title, m.year, m.overview, m.poster_path, \
         m.release_date, m.cinema_date, m.digital_date, m.runtime_min, m.monitored, \
         m.quality_profile_id, p.name AS profile_name, m.root_folder, m.minimum_availability, \
         m.status, m.has_file, m.file_path, m.current_quality, m.current_score, m.size_bytes, m.added_at, m.last_searched_at \
         FROM arr_movies m LEFT JOIN arr_quality_profiles p ON p.id = m.quality_profile_id \
         ORDER BY m.has_file ASC, m.title COLLATE NOCASE",
    )
    .fetch_all(&s.db)
    .await?;
    for r in &mut rows {
        r.poster_url = image_url(&r.poster_path, "w342");
    }
    Ok(Json(rows))
}

#[derive(Deserialize)]
struct AddMovieReq {
    tmdb_id: i64,
    quality_profile_id: Option<i64>,
    root_folder: Option<String>,
    minimum_availability: Option<String>,
    #[serde(default = "yes")]
    monitored: bool,
    #[serde(default = "yes")]
    search_now: bool,
}

async fn add_movie(
    State(s): State<AppState>,
    _: AdminUser,
    Json(req): Json<AddMovieReq>,
) -> ApiResult<Value> {
    let id = super::add_or_monitor_movie(
        &s,
        req.tmdb_id,
        req.quality_profile_id,
        req.root_folder,
        req.minimum_availability,
        req.monitored,
        req.search_now,
    )
    .await
    .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?;
    Ok(Json(json!({ "id": id })))
}

#[derive(Deserialize)]
struct UpdateMovieReq {
    monitored: Option<bool>,
    quality_profile_id: Option<i64>,
    root_folder: Option<String>,
    minimum_availability: Option<String>,
}

async fn update_movie(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
    Json(req): Json<UpdateMovieReq>,
) -> Result<StatusCode, ApiError> {
    if let Some(m) = req.monitored {
        sqlx::query("UPDATE arr_movies SET monitored = ?, updated_at = ? WHERE id = ?")
            .bind(m)
            .bind(now())
            .bind(id)
            .execute(&s.db)
            .await?;
    }
    if let Some(p) = req.quality_profile_id {
        sqlx::query("UPDATE arr_movies SET quality_profile_id = ?, updated_at = ? WHERE id = ?")
            .bind(p)
            .bind(now())
            .bind(id)
            .execute(&s.db)
            .await?;
    }
    if let Some(r) = req.root_folder.filter(|x| !x.trim().is_empty()) {
        sqlx::query("UPDATE arr_movies SET root_folder = ?, updated_at = ? WHERE id = ?")
            .bind(r.trim())
            .bind(now())
            .bind(id)
            .execute(&s.db)
            .await?;
    }
    if let Some(a) = req.minimum_availability.filter(|x| matches!(x.as_str(), "announced" | "in_cinemas" | "released")) {
        sqlx::query("UPDATE arr_movies SET minimum_availability = ?, updated_at = ? WHERE id = ?")
            .bind(a)
            .bind(now())
            .bind(id)
            .execute(&s.db)
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct DeleteOpts {
    #[serde(default)]
    exclude: bool,
}

async fn delete_movie(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
    Query(opts): Query<DeleteOpts>,
) -> Result<StatusCode, ApiError> {
    let tmdb_id: Option<i64> = sqlx::query_scalar("SELECT tmdb_id FROM arr_movies WHERE id = ?")
        .bind(id)
        .fetch_optional(&s.db)
        .await?;
    let tmdb_id = tmdb_id.ok_or(ApiError::NotFound)?;
    super::remove_movie_by_tmdb(&s, tmdb_id, opts.exclude)
        .await
        .map_err(ApiError::Other)?;
    Ok(StatusCode::NO_CONTENT)
}

async fn search_movie(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<Value> {
    let grabbed = super::search_and_grab_movie(&s, id)
        .await
        .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?;
    Ok(Json(json!({ "grabbed": grabbed })))
}

async fn movie_releases(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<Vec<super::scorer::ScoredRelease>> {
    let list = super::search_movie_releases(&s, id)
        .await
        .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?;
    Ok(Json(list))
}

// ---------- Monitored Shows ----------

#[derive(Serialize, sqlx::FromRow)]
struct ShowRow {
    id: i64,
    tmdb_id: i64,
    tvdb_id: Option<i64>,
    title: String,
    year: Option<i64>,
    overview: Option<String>,
    #[serde(skip)]
    poster_path: Option<String>,
    #[sqlx(skip)]
    poster_url: Option<String>,
    network: Option<String>,
    show_status: Option<String>,
    monitored: bool,
    monitor_new_seasons: bool,
    season_folder: bool,
    quality_profile_id: Option<i64>,
    profile_name: Option<String>,
    root_folder: String,
    episode_count: i64,
    episode_file_count: i64,
    season_count: i64,
    added_at: String,
    last_searched_at: Option<String>,
}

async fn list_shows(State(s): State<AppState>, _: AdminUser) -> ApiResult<Vec<ShowRow>> {
    let mut rows: Vec<ShowRow> = sqlx::query_as(
        "SELECT sh.id, sh.tmdb_id, sh.tvdb_id, sh.title, sh.year, sh.overview, sh.poster_path, \
         sh.network, sh.show_status, sh.monitored, sh.monitor_new_seasons, sh.season_folder, \
         sh.quality_profile_id, p.name AS profile_name, sh.root_folder, \
         (SELECT COUNT(*) FROM arr_episodes e WHERE e.show_id = sh.id AND e.season_number > 0) AS episode_count, \
         (SELECT COUNT(*) FROM arr_episodes e WHERE e.show_id = sh.id AND e.season_number > 0 AND e.has_file = 1) AS episode_file_count, \
         (SELECT COUNT(*) FROM arr_seasons sn WHERE sn.show_id = sh.id AND sn.season_number > 0) AS season_count, \
         sh.added_at, sh.last_searched_at \
         FROM arr_shows sh LEFT JOIN arr_quality_profiles p ON p.id = sh.quality_profile_id \
         ORDER BY sh.title COLLATE NOCASE",
    )
    .fetch_all(&s.db)
    .await?;
    for r in &mut rows {
        r.poster_url = image_url(&r.poster_path, "w342");
    }
    Ok(Json(rows))
}

#[derive(Serialize, sqlx::FromRow)]
struct EpisodeRow {
    id: i64,
    season_number: i64,
    episode_number: i64,
    title: Option<String>,
    air_date: Option<String>,
    monitored: bool,
    has_file: bool,
    file_path: Option<String>,
    current_quality: Option<String>,
    size_bytes: i64,
}

#[derive(Serialize)]
struct SeasonDetail {
    season_number: i64,
    monitored: bool,
    episodes: Vec<EpisodeRow>,
}

#[derive(Serialize)]
struct ShowDetail {
    show: ShowRow,
    seasons: Vec<SeasonDetail>,
}

async fn get_show(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> ApiResult<ShowDetail> {
    let mut show: ShowRow = sqlx::query_as(
        "SELECT sh.id, sh.tmdb_id, sh.tvdb_id, sh.title, sh.year, sh.overview, sh.poster_path, \
         sh.network, sh.show_status, sh.monitored, sh.monitor_new_seasons, sh.season_folder, \
         sh.quality_profile_id, p.name AS profile_name, sh.root_folder, \
         (SELECT COUNT(*) FROM arr_episodes e WHERE e.show_id = sh.id AND e.season_number > 0) AS episode_count, \
         (SELECT COUNT(*) FROM arr_episodes e WHERE e.show_id = sh.id AND e.season_number > 0 AND e.has_file = 1) AS episode_file_count, \
         (SELECT COUNT(*) FROM arr_seasons sn WHERE sn.show_id = sh.id AND sn.season_number > 0) AS season_count, \
         sh.added_at, sh.last_searched_at \
         FROM arr_shows sh LEFT JOIN arr_quality_profiles p ON p.id = sh.quality_profile_id WHERE sh.id = ?",
    )
    .bind(id)
    .fetch_optional(&s.db)
    .await?
    .ok_or(ApiError::NotFound)?;
    show.poster_url = image_url(&show.poster_path, "w342");

    let season_rows: Vec<(i64, bool)> = sqlx::query_as(
        "SELECT season_number, monitored FROM arr_seasons WHERE show_id = ? AND season_number > 0 ORDER BY season_number DESC",
    )
    .bind(id)
    .fetch_all(&s.db)
    .await?;
    let eps: Vec<EpisodeRow> = sqlx::query_as(
        "SELECT id, season_number, episode_number, title, air_date, monitored, has_file, file_path, current_quality, size_bytes \
         FROM arr_episodes WHERE show_id = ? AND season_number > 0 ORDER BY season_number DESC, episode_number ASC",
    )
    .bind(id)
    .fetch_all(&s.db)
    .await?;

    let mut seasons = Vec::new();
    for (sn, mon) in season_rows {
        let season_eps = eps
            .iter()
            .filter(|e| e.season_number == sn)
            .map(|e| EpisodeRow {
                id: e.id,
                season_number: e.season_number,
                episode_number: e.episode_number,
                title: e.title.clone(),
                air_date: e.air_date.clone(),
                monitored: e.monitored,
                has_file: e.has_file,
                file_path: e.file_path.clone(),
                current_quality: e.current_quality.clone(),
                size_bytes: e.size_bytes,
            })
            .collect();
        seasons.push(SeasonDetail { season_number: sn, monitored: mon, episodes: season_eps });
    }
    Ok(Json(ShowDetail { show, seasons }))
}

#[derive(Deserialize)]
struct AddShowReq {
    tmdb_id: i64,
    seasons: Option<Vec<i64>>,
    quality_profile_id: Option<i64>,
    root_folder: Option<String>,
    season_folder: Option<bool>,
    #[serde(default = "yes")]
    monitored: bool,
    #[serde(default = "yes")]
    monitor_new_seasons: bool,
    #[serde(default = "yes")]
    search_now: bool,
}

async fn add_show(
    State(s): State<AppState>,
    _: AdminUser,
    Json(req): Json<AddShowReq>,
) -> ApiResult<Value> {
    let id = super::add_or_monitor_show(
        &s,
        req.tmdb_id,
        req.seasons.as_deref(),
        req.quality_profile_id,
        req.root_folder,
        req.season_folder,
        req.monitored,
        req.monitor_new_seasons,
        req.search_now,
    )
    .await
    .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?;
    Ok(Json(json!({ "id": id })))
}

#[derive(Deserialize)]
struct UpdateShowReq {
    monitored: Option<bool>,
    monitor_new_seasons: Option<bool>,
    season_folder: Option<bool>,
    quality_profile_id: Option<i64>,
    root_folder: Option<String>,
}

async fn update_show(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
    Json(req): Json<UpdateShowReq>,
) -> Result<StatusCode, ApiError> {
    if let Some(m) = req.monitored {
        sqlx::query("UPDATE arr_shows SET monitored = ?, updated_at = ? WHERE id = ?")
            .bind(m)
            .bind(now())
            .bind(id)
            .execute(&s.db)
            .await?;
    }
    if let Some(m) = req.monitor_new_seasons {
        sqlx::query("UPDATE arr_shows SET monitor_new_seasons = ?, updated_at = ? WHERE id = ?")
            .bind(m)
            .bind(now())
            .bind(id)
            .execute(&s.db)
            .await?;
    }
    if let Some(sf) = req.season_folder {
        sqlx::query("UPDATE arr_shows SET season_folder = ?, updated_at = ? WHERE id = ?")
            .bind(sf)
            .bind(now())
            .bind(id)
            .execute(&s.db)
            .await?;
    }
    if let Some(p) = req.quality_profile_id {
        sqlx::query("UPDATE arr_shows SET quality_profile_id = ?, updated_at = ? WHERE id = ?")
            .bind(p)
            .bind(now())
            .bind(id)
            .execute(&s.db)
            .await?;
    }
    if let Some(r) = req.root_folder.filter(|x| !x.trim().is_empty()) {
        sqlx::query("UPDATE arr_shows SET root_folder = ?, updated_at = ? WHERE id = ?")
            .bind(r.trim())
            .bind(now())
            .bind(id)
            .execute(&s.db)
            .await?;
    }
    Ok(StatusCode::NO_CONTENT)
}

async fn delete_show(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
    Query(opts): Query<DeleteOpts>,
) -> Result<StatusCode, ApiError> {
    let tmdb_id: Option<i64> = sqlx::query_scalar("SELECT tmdb_id FROM arr_shows WHERE id = ?")
        .bind(id)
        .fetch_optional(&s.db)
        .await?;
    let tmdb_id = tmdb_id.ok_or(ApiError::NotFound)?;
    super::remove_show_by_tmdb(&s, tmdb_id, opts.exclude)
        .await
        .map_err(ApiError::Other)?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ShowSearchReq {
    season: Option<i64>,
    episode: Option<i64>,
}

async fn search_show(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
    Json(req): Json<ShowSearchReq>,
) -> ApiResult<Value> {
    let grabbed = match (req.season, req.episode) {
        (Some(sn), Some(ep)) => usize::from(
            super::search_episode_and_grab(&s, id, sn, ep)
                .await
                .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?
                .is_some(),
        ),
        (Some(sn), None) => super::search_season_and_grab(&s, id, sn)
            .await
            .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?,
        (None, _) => super::search_show_and_grab(&s, id)
            .await
            .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?,
    };
    Ok(Json(json!({ "grabbed": grabbed })))
}

async fn refresh_show(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    let tmdb_id: i64 = sqlx::query_scalar("SELECT tmdb_id FROM arr_shows WHERE id = ?")
        .bind(id)
        .fetch_optional(&s.db)
        .await?
        .ok_or(ApiError::NotFound)?;
    super::refresh_show_episodes(&s, id, tmdb_id, None)
        .await
        .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct MonitorReq {
    monitored: bool,
}

async fn toggle_season(
    State(s): State<AppState>,
    _: AdminUser,
    Path((id, season)): Path<(i64, i64)>,
    Json(req): Json<MonitorReq>,
) -> Result<StatusCode, ApiError> {
    sqlx::query("UPDATE arr_seasons SET monitored = ? WHERE show_id = ? AND season_number = ?")
        .bind(req.monitored)
        .bind(id)
        .bind(season)
        .execute(&s.db)
        .await?;
    sqlx::query("UPDATE arr_episodes SET monitored = ? WHERE show_id = ? AND season_number = ?")
        .bind(req.monitored)
        .bind(id)
        .bind(season)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn toggle_episode(
    State(s): State<AppState>,
    _: AdminUser,
    Path((id, ep_id)): Path<(i64, i64)>,
    Json(req): Json<MonitorReq>,
) -> Result<StatusCode, ApiError> {
    sqlx::query("UPDATE arr_episodes SET monitored = ? WHERE id = ? AND show_id = ?")
        .bind(req.monitored)
        .bind(ep_id)
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct ShowReleaseQuery {
    season: i64,
    episode: Option<i64>,
}

async fn show_releases(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
    Query(q): Query<ShowReleaseQuery>,
) -> ApiResult<Vec<super::scorer::ScoredRelease>> {
    let list = super::search_show_releases(&s, id, q.season, q.episode)
        .await
        .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?;
    Ok(Json(list))
}

// ---------- Manual Grab & Queue ----------

async fn manual_grab(
    State(s): State<AppState>,
    _: AdminUser,
    Json(input): Json<ManualGrabInput>,
) -> ApiResult<Value> {
    let id = super::grab_cached_release(&s, input)
        .await
        .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?;
    Ok(Json(json!({ "id": id })))
}

#[derive(Serialize, sqlx::FromRow)]
struct QueueRow {
    id: i64,
    client_id: Option<i64>,
    client_name: Option<String>,
    external_id: String,
    kind: String,
    tmdb_id: i64,
    title: String,
    season_number: Option<i64>,
    episode_numbers: String,
    release_title: String,
    indexer_name: String,
    protocol: String,
    quality: String,
    score: i32,
    size_bytes: i64,
    size_left: i64,
    progress: f64,
    status: String,
    output_path: Option<String>,
    error: Option<String>,
    grabbed_at: String,
    updated_at: String,
}

async fn list_queue(State(s): State<AppState>, _: AdminUser) -> ApiResult<Vec<QueueRow>> {
    let rows: Vec<QueueRow> = sqlx::query_as(
        "SELECT d.id, d.client_id, c.name AS client_name, d.external_id, d.kind, d.tmdb_id, d.title, \
         d.season_number, d.episode_numbers, d.release_title, d.indexer_name, d.protocol, d.quality, d.score, \
         d.size_bytes, d.size_left, d.progress, d.status, d.output_path, d.error, d.grabbed_at, d.updated_at \
         FROM arr_downloads d LEFT JOIN arr_clients c ON c.id = d.client_id \
         WHERE d.status != 'imported' ORDER BY d.grabbed_at DESC LIMIT 200",
    )
    .fetch_all(&s.db)
    .await?;
    Ok(Json(rows))
}

async fn refresh_queue(State(s): State<AppState>, _: AdminUser) -> Result<StatusCode, ApiError> {
    super::poll_queue_and_import(&s)
        .await
        .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?;
    Ok(StatusCode::NO_CONTENT)
}

async fn import_queue_item(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    super::import_tracked_download(&s, id, None)
        .await
        .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Deserialize)]
struct DeleteQueueOpts {
    #[serde(default)]
    blocklist: bool,
    #[serde(default = "yes")]
    remove_from_client: bool,
}

async fn delete_queue_item(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
    Query(opts): Query<DeleteQueueOpts>,
) -> Result<StatusCode, ApiError> {
    #[derive(sqlx::FromRow)]
    struct Row {
        client_id: Option<i64>,
        external_id: String,
        kind: String,
        tmdb_id: i64,
        title: String,
        movie_id: Option<i64>,
        release_title: String,
        indexer_name: String,
        protocol: String,
        quality: String,
    }
    let dl: Row = sqlx::query_as(
        "SELECT client_id, external_id, kind, tmdb_id, title, movie_id, release_title, indexer_name, protocol, quality FROM arr_downloads WHERE id = ?",
    )
    .bind(id)
    .fetch_optional(&s.db)
    .await?
    .ok_or(ApiError::NotFound)?;

    if opts.remove_from_client {
        if let Some(cid) = dl.client_id {
            if let Ok(Some(c)) = sqlx::query_as::<_, DownloadClient>("SELECT * FROM arr_clients WHERE id = ?")
                .bind(cid)
                .fetch_optional(&s.db)
                .await
            {
                let _ = client::remove_download(&c, &dl.external_id, true).await;
            }
        }
    }
    if opts.blocklist {
        let _ = sqlx::query(
            "INSERT OR IGNORE INTO arr_blocklist (kind, tmdb_id, title, release_title, indexer_name, protocol, quality, reason, created_at) \
             VALUES (?, ?, ?, ?, ?, ?, ?, 'Removed by Admin', ?)",
        )
        .bind(&dl.kind)
        .bind(dl.tmdb_id)
        .bind(&dl.title)
        .bind(&dl.release_title)
        .bind(&dl.indexer_name)
        .bind(&dl.protocol)
        .bind(&dl.quality)
        .bind(now())
        .execute(&s.db)
        .await;
    }
    sqlx::query("DELETE FROM arr_downloads WHERE id = ?")
        .bind(id)
        .execute(&s.db)
        .await?;
    if let Some(mid) = dl.movie_id {
        let _ = sqlx::query(
            "UPDATE arr_movies SET status = CASE WHEN has_file = 1 THEN 'downloaded' ELSE 'missing' END, updated_at = ? WHERE id = ?",
        )
        .bind(now())
        .bind(mid)
        .execute(&s.db)
        .await;
    }
    Ok(StatusCode::NO_CONTENT)
}

// ---------- History, Blocklist, Exclusions, Sync ----------

#[derive(Serialize, sqlx::FromRow)]
struct HistoryRow {
    id: i64,
    kind: String,
    tmdb_id: i64,
    title: String,
    season_number: Option<i64>,
    episode_number: Option<i64>,
    event_type: String,
    release_title: String,
    quality: String,
    score: i32,
    indexer_name: String,
    download_client: String,
    file_path: Option<String>,
    details: Option<String>,
    created_at: String,
}

async fn list_history(State(s): State<AppState>, _: AdminUser) -> ApiResult<Vec<HistoryRow>> {
    Ok(Json(
        sqlx::query_as("SELECT * FROM arr_history ORDER BY created_at DESC, id DESC LIMIT 200")
            .fetch_all(&s.db)
            .await?,
    ))
}

#[derive(Serialize, sqlx::FromRow)]
struct BlocklistRow {
    id: i64,
    kind: String,
    tmdb_id: i64,
    title: String,
    release_title: String,
    indexer_name: String,
    protocol: String,
    quality: String,
    reason: String,
    created_at: String,
}

async fn list_blocklist(State(s): State<AppState>, _: AdminUser) -> ApiResult<Vec<BlocklistRow>> {
    Ok(Json(
        sqlx::query_as("SELECT * FROM arr_blocklist ORDER BY created_at DESC, id DESC LIMIT 200")
            .fetch_all(&s.db)
            .await?,
    ))
}

async fn delete_blocklist(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM arr_blocklist WHERE id = ?")
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

#[derive(Serialize, sqlx::FromRow)]
struct ExclusionRow {
    id: i64,
    kind: String,
    tmdb_id: i64,
    title: String,
    year: Option<i64>,
    created_at: String,
}

async fn list_exclusions(State(s): State<AppState>, _: AdminUser) -> ApiResult<Vec<ExclusionRow>> {
    Ok(Json(
        sqlx::query_as("SELECT * FROM arr_exclusions ORDER BY created_at DESC, id DESC LIMIT 200")
            .fetch_all(&s.db)
            .await?,
    ))
}

async fn delete_exclusion(
    State(s): State<AppState>,
    _: AdminUser,
    Path(id): Path<i64>,
) -> Result<StatusCode, ApiError> {
    sqlx::query("DELETE FROM arr_exclusions WHERE id = ?")
        .bind(id)
        .execute(&s.db)
        .await?;
    Ok(StatusCode::NO_CONTENT)
}

async fn sync_library(State(s): State<AppState>, _: AdminUser) -> ApiResult<Value> {
    let (movies, shows) = super::sync_library(&s).await.map_err(ApiError::Other)?;
    Ok(Json(json!({ "movies": movies, "shows": shows })))
}

async fn sync_rss(State(s): State<AppState>, _: AdminUser) -> ApiResult<Value> {
    let grabbed = super::run_rss_sync(&s)
        .await
        .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?;
    Ok(Json(json!({ "grabbed": grabbed })))
}

async fn search_missing(State(s): State<AppState>, _: AdminUser) -> ApiResult<Value> {
    let grabbed = super::search_all_missing(&s)
        .await
        .map_err(|e| ApiError::BadRequest(format!("{e:#}")))?;
    Ok(Json(json!({ "grabbed": grabbed })))
}
